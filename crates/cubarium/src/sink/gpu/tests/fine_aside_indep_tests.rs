//! FINE-ASIDE (independent test pass): the fine models' static list (plants, cover bricks,
//! buildings) made on the lister thread, end to end through the hosted presenter.
//! Expectations come from the package's requirements (as revised for 6 and 7 after a real
//! capture hit the stall path), not from the code:
//! 1. nothing is missing while the camera moves (orbits and pans at several speeds);
//! 2. at rest, with the clocks running, the aside picture is the sync picture;
//! 3. a cut, a resize, a projection change, a parallel zoom and a switch change each draw their
//!    own exact list in their first picture;
//! 4. a list asked before the render core was dropped is never installed;
//! 5. an animal is drawn at this picture's pose while the static list is several pictures old;
//! 6a. a late list is not a fault: a small move past the guard while the books are out draws
//!    the list it has, without waiting;
//! 6b. a discontinuity while the books are out waits for them (past `WAIT`, up to `STALL`)
//!    and draws its own exact list, no fault;
//! 6c. a stalled or panicking list is a bounded fault, the fine models come back in full, and
//!    the lister is tried again later;
//! 7. a vine job held running does not delay a fine job.
//!
//! The oracle is the synchronous path (`CUBARIUM_FINE_LISTS` unset, `free_set_fine_lists(false)`)
//! run through the same script on a fresh driver: the same cameras, the same world clock and
//! the same presenter clock (`set_presenter_clock`, which is the fine pass's `now`: fades,
//! hysteresis, appear and the animals' rig steps), so the two runs differ only in where the
//! static list is made. The scene keeps every clock the list carries constant (bloomcrowns,
//! which do not glow; velvetpad, a moss the wind does not move; a paused world, so nothing
//! grows) and the motions small (the sync run's levels are checked constant), so equality is
//! byte for byte with no tolerance.
//!
//! Hooks used (the fix may move them; each test names its own): the sink's link state
//! (`fine_aside_state`: `trial` to hold or fail the lister's next jobs, `dropped`), the
//! picture's meter (`fine_aside_meter`, the `free_submit` row's `fine_list_*` fields),
//! `fine_lists()`, and for requirement 7 `Lister::spawn_with` / `VineAside::with_lister`.
//!
//! GPU; one test a process, as the neighbours.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::fine_aside::{FineLists, Trial};
use crate::sink::gpu::voxel::lister::{Lister, STALL, VineAside, VineJob, VinePlan, VineRun, WAIT};
use crate::voxel::buildings::{Standing, Subject};
use crate::voxel::vine_fine::draw::{Counts, Picked};
use cubarium_gpu::wgpu_backend::render_core::fine::aside::AsideMeter;
use cubarium_voxel_flora::{PlantStage, Site, Species};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

/// Presenter calls a settle may take at most (a bound, not a pace).
const PASSES: usize = 200;
/// The wall time a settle may take past its calls (the guard's stillness is wall time).
const SETTLE_WALL: Duration = Duration::from_secs(3);
/// The presenter clock's step a settling call takes (fades and appearances finish in a few).
const SETTLE_DT: f64 = 0.25;
/// The presenter clock's step between the pictures of a script (a 60 Hz picture).
const DT: f64 = 1.0 / 60.0;

fn camera() -> CoreCamera {
    CoreCamera::perspective([15.0, 4.0, 6.5], 20.0, -25.0, 45.0, 11.0)
}

/// A far jump: the meadow seen from the other side.
fn cut_camera() -> CoreCamera {
    CoreCamera::perspective([15.0, 4.0, 6.5], 200.0, -30.0, 45.0, 9.0)
}

/// The driver: fine models on, plants drawn as models, the app's four-sample look (a mapped
/// sun), constant light, each free frame read back in the pass that drew it; the static list
/// on the lister (`aside`) or on the picture thread; vines on (and chosen on the lister) only
/// when asked.
fn driver(aside: bool, vines: bool) -> Driver {
    let mut d = driver_configured(true, false, true, true, Some(PlantDraw::Models), |cfg| {
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.3, -1.0, 0.2];
        cfg.light.vine_fine_workers = 1;
        cfg.render.meadow.cover_looks = true;
        cfg.render.fit = crate::voxel::FitSchedule { strikes: 1_000_000, retry_s: 0.0, retry_max_s: 0.0, forget_s: 1e6, room_margin: 1.0 };
    });
    d.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    d.host.free_set_look(CoreLook::four_samples());
    d.host.free_set_sync(true);
    d.host.set_vine_fine(vines);
    d.host.free_set_vine_lists(vines);
    d.host.free_set_fine_lists(aside);
    // The app's hook reads the cover looks' faces (`[render.meadow] cover_looks`, on by
    // default); this driver's copier is made bare.
    d.hook.copier.set_cover_looks(d.host.shared.cfg.render.meadow.cover_looks);
    d
}

/// The richer meadow: three grown bloomcrowns, a row of velvetpad (cover bricks) in front, a
/// frondgrazer among them (`animal`, a rigged fine animal); a beacon is stood behind them at install ([`Rig::new`]).
fn meadow(animal: bool) -> (Live, Option<u64>) {
    meadow_with(animal, true)
}

/// [`meadow`], its cover bricks left out when `!cover`.
fn meadow_with(animal: bool, cover: bool) -> (Live, Option<u64>) {
    let mut live = plot(false);
    for (x, z) in [(12, 6), (15, 8), (18, 5)] {
        let _ = live.seed(x, z, Species::Bloomcrown);
    }
    for x in (13..=16).filter(|_| cover) {
        let site = Site { x, y: 2, z: 4 };
        live.flora.place_plant(&live.world, Species::Velvetpad, site, PlantStage::Mature)
            .unwrap_or_else(|e| panic!("fixture: a velvetpad at {site:?}: {e}"));
    }
    let id = animal.then(|| {
        use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};
        assert!(live.fauna.apply(&live.world, AnimalCommand::IntroduceFounder {
            x: 13, z: 5, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0,
        }), "fixture: a frondgrazer placed");
        live.fauna.view().animals[0].id
    });
    (live, id)
}

/// The same bloomcrowns in front of a rock wall (z 6) with a vine on it (requirement 7).
fn walled() -> Live {
    let mut live = plot(true);
    let _ = vine(&mut live, 8);
    for (x, z) in [(12, 3), (15, 4), (18, 3)] {
        let _ = live.seed(x, z, Species::Bloomcrown);
    }
    live
}

fn with_state<R>(d: &Driver, f: impl FnOnce(&mut SinkState) -> R) -> R {
    let mut guard = d.host.shared.sink.lock().unwrap();
    f(guard.as_mut().expect("an installed world"))
}

fn gpu(d: &Driver) -> Arc<cubarium_gpu::Gpu> {
    d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.gpu.clone()
}

/// One picture and what the sink says of it.
#[derive(Clone)]
struct Pic {
    rgba: Vec<u8>,
    lists: FineLists,
    meter: Option<AsideMeter>,
    /// The drawn (merged) list's instances, by level, and mid-fade.
    instances: u32,
    per_level: [u32; 8],
    fading: u32,
    took: Duration,
}

impl std::fmt::Debug for Pic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {} instances {:?} fading {} took {:?} meter {:?}", self.lists, self.instances, self.per_level, self.fading, self.took, self.meter)
    }
}

/// A driver with its presenter clock (the fine pass's `now`) in the test's hands.
struct Rig {
    d: Driver,
    /// Presenter seconds since the sink opened.
    t: f64,
}

impl Rig {
    /// The scene installed and its first picture drawn at [`camera`]: the world's voxels taken
    /// as 125 mm for the fine pass (the plants' models are baked so), a beacon standing (its
    /// candidates loaded first), the presenter clock at zero.
    fn new(aside: bool, vines: bool, live: &Live) -> Rig {
        let mut d = driver(aside, vines);
        let _ = first_with(&mut d, live, camera(), |st| {
            st.sink.fine_voxel_m = 0.125;
            st.sink.fine_assets = None;
            st.sink.fine_models = None;
            assert!(st.sink.wait_buildings(Duration::from_secs(60)), "fixture: the building candidates load");
            st.sink.set_standing(vec![Standing { id: 7, subject: Subject::Beacon, anchor: [21.0, 3.0, 9.0], cells: Vec::new() }]);
            let base = st.sink.opened;
            st.sink.set_presenter_clock(Some(base));
        });
        Rig { d, t: 0.0 }
    }

    fn set_clock(&mut self, t: f64) {
        self.t = t;
        with_state(&self.d, |st| {
            let base = st.sink.opened;
            st.sink.set_presenter_clock(Some(base + Duration::from_secs_f64(t)));
        });
    }

    fn tick(&mut self, dt: f64) {
        self.set_clock(self.t + dt);
    }

    /// The presenter clock moved on to the next whole hundred seconds: two runs whose settles
    /// took different numbers of calls go on at the same clock.
    fn checkpoint(&mut self) {
        let next = (self.t / 100.0).floor() * 100.0 + 100.0;
        self.set_clock(next);
    }

    fn lists(&self) -> FineLists {
        with_state(&self.d, |st| st.sink.fine_lists())
    }

    fn link<R>(&self, f: impl FnOnce(&mut crate::sink::gpu::voxel::fine_aside::LinkState) -> R) -> R {
        let state = with_state(&self.d, |st| st.sink.fine_aside_state()).expect("the lister's link");
        let mut st = state.lock().unwrap();
        f(&mut st)
    }

    /// Present until the plants owe nothing and two calls in a row draw nothing, the clock
    /// moving [`SETTLE_DT`] a call; then the clock to the next checkpoint. The newest picture.
    fn settle(&mut self, what: &str) -> Option<Vec<u8>> {
        let (mut picture, mut quiet, mut last) = (None, 0, String::new());
        // Bounded in calls and, since the fix, in time as well: a guarded list is drawn again
        // until the guard falls still, which takes `lister::STILL` of wall time however fast the
        // calls come. Past PASSES the presenter clock stands (the checkpoint still aligns the two
        // runs) and each call waits a little, for SETTLE_WALL at most.
        let began = Instant::now();
        for pass in 0usize.. {
            if pass >= PASSES {
                if began.elapsed() >= SETTLE_WALL {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            } else {
                self.tick(SETTLE_DT);
            }
            let frame = self.d.frame().filter(|f| f.free);
            let arriving = with_state(&self.d, |st| st.sink.fine_plants_arriving() || st.sink.cover_owed());
            last = with_state(&self.d, |st| format!("frame {} plants arriving {} (stats {:?}) cover owed {} lists {:?} meter {:?} core {}",
                frame.is_some(), st.sink.fine_plants_arriving(), st.sink.fine_plant_stats().map(|s| (s.drawn, s.arriving)), st.sink.cover_owed(),
                st.sink.fine_lists(), st.sink.fine_aside_meter(), st.sink.core.is_some()));
            match frame {
                Some(f) => {
                    quiet = 0;
                    picture = Some(f.rgba);
                }
                None if !arriving => {
                    quiet += 1;
                    if quiet >= 2 {
                        self.checkpoint();
                        return picture;
                    }
                }
                None => quiet = 0,
            }
        }
        panic!("{what}: never settled in {PASSES} presenter calls; the last: {last}");
    }

    /// One forced picture, the clock moved `dt` first.
    fn shot(&mut self, dt: f64, what: &str) -> Pic {
        self.tick(dt);
        with_state(&self.d, |st| st.free_drawn = None);
        for _ in 0..8 {
            let before = with_state(&self.d, |st| st.sink.frames);
            let at = Instant::now();
            let frame = self.d.frame().filter(|f| f.free);
            let took = at.elapsed();
            let (drew, lists, meter, stats) = with_state(&self.d, |st| {
                (st.sink.frames > before, st.sink.fine_lists(), st.sink.fine_aside_meter(),
                    st.sink.core.as_ref().and_then(|(c, _)| c.fine_stats()))
            });
            if drew {
                let rgba = frame.unwrap_or_else(|| panic!("{what}: a picture drawn but not handed over (sync read-back)")).rgba;
                let s = stats.unwrap_or_default();
                return Pic { rgba, lists, meter, instances: s.instances, per_level: s.per_level, fading: s.fading, took };
            }
        }
        panic!("{what}: no picture drawn in eight presenter calls");
    }

    /// On the lister's run, [`Self::hold`]; on the picture thread's, one picture as the hold's
    /// usually is. Either way the clock then goes to the next checkpoint, so the two runs go on
    /// at the same clock however many pictures the hold took.
    fn hold_or_shot(&mut self, on: bool) -> Option<Gate> {
        let gate = if on { Some(self.hold(false)) } else {
            let _ = self.shot(DT, "a picture as the hold's");
            None
        };
        self.checkpoint();
        gate
    }

    /// Hold (or fail) the lister's next fine job: forced pictures at rest, the clock moving a
    /// picture's step (a picture at the same clock and camera keeps the fine frame and asks
    /// nothing), until one has posted a job the hold took and the lister has started it.
    fn hold(&mut self, panic: bool) -> Gate {
        let (release, held) = mpsc::channel::<()>();
        let (started, wait) = mpsc::channel::<()>();
        self.link(|l| l.trial = Trial { hold: (!panic).then(|| Arc::new(Mutex::new(held))), panic, started: Some(started) });
        for i in 0..6 {
            let _ = self.shot(DT, "a picture posting the held job");
            if wait.recv_timeout(Duration::from_secs(2)).is_ok() {
                self.link(|l| l.trial = Trial::default());
                return Gate { release: Some(release) };
            }
            eprintln!("hold: picture {i} posted no job");
        }
        panic!("fixture: no fine job was posted and started in six pictures");
    }
}

/// The lister's held job: released when dropped.
struct Gate {
    release: Option<mpsc::Sender<()>>,
}

impl Gate {
    fn release(&mut self) {
        self.release.take();
    }

    /// Released from another thread after `after` (the time a long job takes).
    fn release_after(mut self, after: Duration) -> std::thread::JoinHandle<()> {
        let tx = self.release.take();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            drop(tx);
        })
    }
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    if a.len() != b.len() {
        return usize::MAX;
    }
    changed(a, b)
}

/// Every labelled picture of the lister's run against the picture thread's: their labels
/// match, and each pair is the same picture byte for byte. Mismatches are listed (and dumped
/// under `CUBARIUM_VANISH_DUMP` when the picture is the test's size).
fn compare(what: &str, aside: &[(String, Pic)], sync: &[(String, Pic)]) {
    assert_eq!(aside.iter().map(|p| &p.0).collect::<Vec<_>>(), sync.iter().map(|p| &p.0).collect::<Vec<_>>(), "{what}: the two runs' scripts");
    let mut bad = Vec::new();
    if let (Some(a), Some(b)) = (aside.first(), sync.first())
        && a.1.rgba.len() == (SIZE.0 * SIZE.1 * 4) as usize && b.1.rgba.len() == a.1.rgba.len()
    {
        dump(&format!("{what} first"), &[("aside", a.1.rgba.as_slice()), ("sync", b.1.rgba.as_slice())]);
    }
    for ((label, a), (_, b)) in aside.iter().zip(sync) {
        let n = differing(&a.rgba, &b.rgba);
        if n != 0 {
            if a.rgba.len() == (SIZE.0 * SIZE.1 * 4) as usize && b.rgba.len() == a.rgba.len() {
                dump(&format!("{what} {label}"), &[("aside", a.rgba.as_slice()), ("sync", b.rgba.as_slice())]);
            }
            bad.push(format!("{label}: {n} px differ; aside {a:?}; sync {b:?}"));
        }
    }
    assert!(bad.is_empty(), "{what}: {} of {} aside pictures differ from the sync pictures:\n{}", bad.len(), aside.len(), bad.join("\n"));
}

/// The scene's parts the fixture needs drawn: fine plants, cover bricks, the beacon.
fn fixture_parts(r: &Rig) {
    with_state(&r.d, |st| {
        let plants = st.sink.fine_plant_stats().map_or(0, |s| s.drawn);
        let cover = st.sink.cover_scene.instances(0).len();
        let lib = st.sink.buildings_library().0.expect("fixture: the building candidates");
        let store = crate::voxel::buildings::instances(&st.sink.buildings.standing, lib, &st.sink.buildings.config, 0).0.len();
        assert!(plants > 0 && cover > 0 && store == 1, "fixture: plants drawn fine {plants}, cover bricks {cover}, buildings {store}");
    });
}

/// Run `script` on the lister (`true`) and on the picture thread, each on a fresh driver.
fn both(live: &Live, script: impl Fn(&mut Rig, bool) -> Vec<(String, Pic)>) -> (Vec<(String, Pic)>, Vec<(String, Pic)>) {
    let aside = {
        let mut r = Rig::new(true, false, live);
        let p = script(&mut r, true);
        assert!(gpu(&r.d).take_errors().is_empty(), "GPU errors in the lister's run");
        p
    };
    let sync = {
        let mut r = Rig::new(false, false, live);
        let p = script(&mut r, false);
        assert_eq!(r.lists(), FineLists::Sync, "fixture: the sync run stayed on the picture thread");
        assert!(gpu(&r.d).take_errors().is_empty(), "GPU errors in the sync run");
        p
    };
    (aside, sync)
}

/// **Requirement 1: nothing is missing while the camera moves.** Over a paused world, an orbit
/// and a pan each at three speeds (0.2, 0.6 and 1.5 degrees, 0.05, 0.15 and 0.4 voxels a
/// picture, back and forth so the scene stays in view and no level changes: the sync run's
/// levels are checked constant), every picture drawn on the lister's path is the picture
/// thread's picture of the same camera and clocks. A plant, brick, building or animal one
/// shows and the other lacks fails it. Not vacuous: some of the lister's pictures drew a
/// guarded list (one made for an earlier camera). Hooks: the meter's `guard`.
fn moving(cover: bool) {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow_with(true, cover);
    let moves: [(&str, f32, f32, usize); 6] = [
        ("orbit 0.2", 0.2, 0.0, 8), ("orbit -0.6", -0.6, 0.0, 8), ("orbit 1.5", 1.5, 0.0, 4),
        ("pan 0.05", 0.0, 0.05, 8), ("pan -0.15", 0.0, -0.15, 6), ("pan 0.4", 0.0, 0.4, 3),
    ];
    let (aside, sync) = both(&live, |r, on| {
        let _ = r.settle("the meadow");
        if cover {
            fixture_parts(r);
        }
        let mut cam = camera();
        let mut out = vec![("rest".to_string(), r.shot(DT, "rest"))];
        for (label, yaw, pan, n) in moves {
            for i in 0..n {
                cam.orbit(yaw, 0.0);
                cam.pan(pan, 0.0);
                r.d.host.free_place(cam);
                out.push((format!("{label} #{i}"), r.shot(DT, label)));
            }
        }
        if on {
            assert!(out[0].1.meter.is_some_and(|m| m.instances > 0), "fixture: the lister's list is drawn at rest: {:?}", out[0].1);
        }
        out
    });
    let levels = sync[0].1.per_level;
    for (label, p) in &sync {
        assert_eq!((p.per_level, p.fading), (levels, 0), "fixture: the sync run's levels moved at {label} (choose a smaller motion)");
    }
    let guarded = aside.iter().filter(|(_, p)| p.meter.is_some_and(|m| m.guard != [0.0, 0.0])).count();
    eprintln!("moving: {guarded} of {} aside pictures drew a guarded list", aside.len());
    compare(&format!("moving camera (cover bricks {cover})"), &aside, &sync);
    assert!(guarded >= 3, "fixture: only {guarded} of the lister's moving pictures drew a guarded list (the path under test was not taken)");
}

#[test]
fn moving_camera_pictures_equal_the_synchronous_pictures() {
    moving(true);
}

/// Requirement 1 without the cover bricks: the same motions over the plants, the beacon and the
/// animal alone (separates a cover-brick loss from the rest).
#[test]
fn moving_camera_pictures_without_cover_bricks_equal_the_synchronous_pictures() {
    moving(false);
}

/// **Requirement 2: at rest the aside picture is the sync picture**, over 24 pictures while
/// the world clock and the presenter clock run (1/30 s a picture), the frondgrazer's rig
/// stepping with them. The list's own clocks are constant in this scene (no glowcap, a moss,
/// a paused world), so no tolerance is allowed. Not vacuous: the lister's lists were drawn
/// (not made on the picture thread) in most pictures. Hooks: the meter's `sync`.
#[test]
fn at_rest_with_the_clocks_running_pictures_equal_the_synchronous_pictures() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow(true);
    let t0 = seconds(&live);
    let (aside, sync) = both(&live, |r, _| {
        let _ = r.settle("the meadow");
        fixture_parts(r);
        (0..24).map(|i| {
            r.d.at(t0 + f64::from(i + 1) / 30.0);
            (format!("rest #{i}"), r.shot(1.0 / 30.0, "rest"))
        }).collect()
    });
    let listed = aside.iter().filter(|(_, p)| p.meter.is_some_and(|m| !m.sync)).count();
    compare("at rest, clocks running", &aside, &sync);
    assert!(listed >= 20, "fixture: only {listed} of 24 pictures drew the lister's list");
}

/// **Requirement 3: a discontinuity draws its own exact list in its first picture.** After a
/// few moving pictures (a guarded list installed, a job out): a cut to the other side, a
/// resize, perspective to parallel, a parallel zoom and a switch change (`cover_far_px`).
/// Each event's first picture on the lister's path made its own list (the meter's `sync`) with
/// no guard, and every picture equals the picture thread's. Hooks: the meter.
#[test]
fn each_discontinuity_draws_its_own_exact_list_in_its_first_picture() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow(true);
    let (aside, sync) = both(&live, |r, on| {
        let _ = r.settle("the meadow");
        let mut out = Vec::new();
        let mut cam = camera();
        // The lead-in's own pictures are requirement 1's; not compared here.
        for _ in 0..3 {
            cam.orbit(0.3, 0.0);
            r.d.host.free_place(cam);
            let _ = r.shot(DT, "lead-in");
        }
        let events: [(&str, Box<dyn Fn(&Driver)>); 5] = [
            ("cut", Box::new(|d: &Driver| d.host.free_place(cut_camera()))),
            ("resize", Box::new(|d: &Driver| d.host.free_set_size((200, 140)))),
            ("parallel", Box::new(|d: &Driver| d.host.free_place(CoreCamera::orthographic([15.0, 4.0, 6.5], 200.0, 30.0, 9.0)))),
            ("zoom", Box::new(|d: &Driver| d.host.free_place(CoreCamera::orthographic([15.0, 4.0, 6.5], 200.0, 30.0, 7.0)))),
            ("switch", Box::new(|d: &Driver| d.host.set_cover_far_px(3.0))),
        ];
        for (label, event) in &events {
            event(&r.d);
            let p = r.shot(DT, label);
            if on {
                let m = p.meter.unwrap_or_else(|| panic!("{label}: no aside meter: {p:?}"));
                assert!(m.sync && m.guard == [0.0, 0.0], "{label}: its first picture drew a list not made for it: {p:?}");
                assert!(m.instances > 0, "fixture: {label} shows static models: {p:?}");
            }
            out.push((format!("{label} first"), p));
            for i in 0..2 {
                out.push((format!("{label} then #{i}"), r.shot(DT, label)));
            }
        }
        out
    });
    compare("discontinuities", &aside, &sync);
}

/// The render core dropped as a core fault drops it (as the vines' independent test does).
fn drop_core(d: &Driver) {
    with_state(d, |st| {
        let fault = cubarium_gpu::wgpu_backend::memory::GpuFault::OutOfMemory("Out of Memory: a core allocation refused (label = 'fine aside test')".into());
        let sub = st.sink.free_core_fault(&mut st.free_flight, SIZE, fault, Instant::now());
        assert!(sub.faulted && st.sink.core.is_none(), "fixture: the core was dropped");
    });
}

/// **Requirement 4: a list asked before the render core was dropped is never installed.** A
/// job held out on the lister; the core dropped; the job let go. When the core and its fine
/// pass are made again, that job's answer is dropped (counted), nothing faults, the path stays
/// on the lister, there are no device errors, and the first picture of the new core and the
/// settled picture are the picture thread's. Hooks: `trial` (hold, started), `dropped`.
#[test]
fn a_list_asked_before_the_core_was_dropped_is_never_installed() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow(true);
    let (aside, sync) = both(&live, |r, on| {
        let _ = r.settle("the meadow");
        let mut gate = r.hold_or_shot(on);
        drop_core(&r.d);
        if let Some(g) = gate.as_mut() {
            g.release();
        }
        let mut first = None;
        for _ in 0..12 {
            let p = r.shot(DT, "after the core's drop");
            if with_state(&r.d, |st| st.sink.core.is_some()) {
                first = Some(p);
                break;
            }
        }
        let first = first.expect("the core was made again within twelve pictures");
        // A fresh pass starts its bodies afresh and keeps drawing a while: a fixed run of
        // pictures (the same in both runs), not a settle.
        let mut last = first.clone();
        for _ in 0..8 {
            last = r.shot(SETTLE_DT, "after the core's drop");
        }
        if on {
            let dropped = r.link(|l| l.dropped);
            assert!(dropped >= 1, "the held job's answer was not dropped as void ({dropped})");
            assert_eq!(r.lists(), FineLists::Aside, "the lister was kept");
            assert!(last.meter.is_some_and(|m| m.faults == 0), "no fault: {last:?}");
        }
        vec![("first of the new core".into(), first), ("eight pictures on".into(), last)]
    });
    compare("after the core's drop", &aside, &sync);
}

/// **Requirement 5: an animal is drawn at this picture's pose while the static list is old.**
/// The lister held (no new static list), the camera still. The frondgrazer is moved two voxels
/// by a paused pose edit (the harness takes one edit a world), then five pictures follow with
/// the presenter clock running 0.2 s a picture (its rig steps). Each picture still drew the list
/// made before the hold (its age in pictures rising) and each equals the picture thread's
/// picture: the animal where it now is and as its rig now poses it, its plain figure hidden.
/// Not vacuous: the move changed the sync picture. Hooks: `trial` (hold), the meter's
/// `list_age_pics` and `sync`, and `animal_poses::Producer::publish_test_edit`.
#[test]
fn an_animal_is_drawn_at_this_pictures_pose_while_the_static_list_is_old() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, id) = meadow(true);
    let id = id.unwrap();
    let (aside, sync) = both(&live, |r, on| {
        let mut live = meadow(true).0;
        let _ = r.settle("the meadow");
        let library = with_state(&r.d, |st| st.sink.packer.models.clone());
        let mut producer = animal_poses::Producer::new(&r.d.host.shared.cfg, live.world.config(), library);
        let _ = producer.initial(live.world.tick(), live.fauna.view());
        let mut gate = r.hold_or_shot(on);
        let mut out = vec![("before".to_string(), r.shot(DT, "before the move"))];
        live.fauna.body_mut(id).pose.x += 2.0 * live.world.config().voxel_m;
        producer.publish_test_edit(&r.d.host.shared.poses, r.d.hook.generation, live.world.tick(), live.fauna.view());
        for i in 0..5 {
            // The pose edit is taken by a presenter call (as the vanish tests' animal edits).
            let _ = r.d.frame();
            let p = r.shot(0.2, "an animal moved");
            if on {
                let m = p.meter.unwrap_or_else(|| panic!("no aside meter: {p:?}"));
                assert!(p.instances > m.instances, "fixture: the animal is in the picture's own (dynamic) list: {p:?}");
                assert!(!m.sync && m.list_age_pics > i, "picture {i} did not draw the held, older list: {p:?}");
            }
            out.push((format!("moved #{i}"), p));
        }
        if let Some(g) = gate.as_mut() {
            g.release();
        }
        out
    });
    let moved = sync.iter().skip(1).filter(|p| p.1.rgba != sync[0].1.rgba).count();
    let posed = sync.windows(2).skip(1).filter(|w| w[0].1.rgba != w[1].1.rgba).count();
    eprintln!("animal: {moved} of 5 sync pictures moved from before, {posed} of 4 changed with the rig's clock");
    assert!(moved == 5, "fixture: the move changed only {moved} of 5 sync pictures");
    compare("an animal moved under an old static list", &aside, &sync);
}

/// **Requirement 6a: a late list is not a fault.** The books out (the lister held) and the
/// camera orbiting 0.3 degrees a picture, so the installed list soon fails to fit by a little:
/// each picture is drawn without waiting (its meter's wait well under `WAIT`), with its static
/// models (the list it has: never animals only), no fault, the path still on the lister. Let
/// go, a newer list is installed (a picture drawing a lister's list of age 0), and the settled
/// picture of the end camera is the picture thread's. Hooks: `trial` (hold), the meter.
#[test]
fn a_late_list_is_drawn_without_waiting_and_is_not_a_fault() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow(true);
    let (aside, sync) = both(&live, |r, on| {
        let _ = r.settle("the meadow");
        let rest = r.shot(DT, "at rest");
        let mut gate = r.hold_or_shot(on);
        let mut cam = camera();
        for i in 0..6 {
            cam.orbit(0.3, 0.0);
            r.d.host.free_place(cam);
            let p = r.shot(DT, "orbiting, books out");
            if on {
                let m = p.meter.unwrap_or_else(|| panic!("picture {i}: no aside meter (the path left the lister): {p:?}"));
                assert!(m.faults == 0 && r.lists() == FineLists::Aside, "picture {i}: a late list was a fault: {p:?}");
                assert!(m.wait_ms < WAIT.as_secs_f64() * 1e3 / 2.0, "picture {i}: waited for the books: {p:?}");
                let had = rest.meter.unwrap().instances;
                assert!(m.instances >= had && had > 0, "picture {i}: drawn without the static models it had ({had}): {p:?}");
            }
        }
        if let Some(g) = gate.as_mut() {
            g.release();
        }
        let mut fresh = false;
        for _ in 0..6 {
            cam.orbit(0.3, 0.0);
            r.d.host.free_place(cam);
            let p = r.shot(DT, "orbiting, let go");
            fresh |= p.meter.is_some_and(|m| !m.sync && m.list_age_pics == 0);
        }
        let _ = r.settle("at the end camera");
        let end = r.shot(DT, "settled");
        if on {
            assert!(fresh, "no list from the lister was installed after the hold was let go");
            assert!(end.meter.is_some_and(|m| m.faults == 0) && r.lists() == FineLists::Aside, "a fault after the late list: {end:?}");
        }
        vec![("settled at the end camera".into(), end)]
    });
    compare("after a late list", &aside, &sync);
}

/// **Requirement 6b: a discontinuity while the books are out waits for them.** For a cut, a
/// resize and a switch change, each with the lister held and let go `2 x WAIT` after the
/// event's picture began: that picture waited (longer than `WAIT`, which is not a fault), drew
/// its own exact list, and equals the picture thread's; no fault, the path still on the lister.
/// Hooks: `trial` (hold), the meter.
#[test]
fn a_discontinuity_while_the_books_are_out_waits_for_them_and_draws_its_own_list() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let (live, _) = meadow(true);
    let late = 2 * WAIT;
    let (aside, sync) = both(&live, |r, on| {
        let mut out = Vec::new();
        let events: [(&str, Box<dyn Fn(&Driver)>); 3] = [
            ("cut", Box::new(|d: &Driver| d.host.free_place(cut_camera()))),
            ("resize", Box::new(|d: &Driver| d.host.free_set_size((200, 140)))),
            ("switch", Box::new(|d: &Driver| d.host.set_cover_far_px(3.0))),
        ];
        for (label, event) in &events {
            let _ = r.settle(label);
            let gate = r.hold_or_shot(on);
            event(&r.d);
            let releaser = gate.map(|g| g.release_after(late));
            let p = r.shot(DT, label);
            if let Some(h) = releaser {
                h.join().unwrap();
                let m = p.meter.unwrap_or_else(|| panic!("{label}: no aside meter (the path left the lister): {p:?}"));
                assert!(m.faults == 0 && r.lists() == FineLists::Aside, "{label}: waiting for the books was a fault: {p:?}");
                assert!(m.sync && m.guard == [0.0, 0.0], "{label}: did not draw its own exact list: {p:?}");
            }
            out.push((format!("{label} first"), p));
        }
        out
    });
    compare("discontinuities with the books out", &aside, &sync);
}

/// What 6c checks after a fault: every picture returns within `STALL` and a margin, the
/// fine models are drawn again in full within six pictures (the picture thread's settled
/// picture of the same camera), and within 40 more the static list is made on the lister
/// again. Hooks: `trial` (hold or panic), `fine_lists()`.
fn fault_case(panic: bool) {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let what = if panic { "a panicking list" } else { "a stalled list" };
    let (live, _) = meadow(true);
    let reference = {
        let mut r = Rig::new(false, false, &live);
        let _ = r.settle("the meadow");
        r.d.host.free_place(cut_camera());
        let _ = r.settle("the cut");
        r.shot(0.5, "the cut, settled")
    };
    let mut r = Rig::new(true, false, &live);
    // Hook (added with the fix): the retry's cool-down is wall-clock time (5 s in play); none here,
    // so "tried again" is judged in pictures, not in how long the machine took to draw them.
    with_state(&r.d, |st| st.sink.fine_aside.cool = Duration::ZERO);
    let _ = r.settle("the meadow");
    let mut gate = r.hold(panic);
    r.d.host.free_place(cut_camera());
    let bound = STALL + Duration::from_secs(2);
    let first = r.shot(DT, "the cut with the job failing");
    assert!(first.took < bound, "{what}: the picture meeting it took {:?} (bound {bound:?})", first.took);
    gate.release();
    let mut whole = None;
    for i in 0..6 {
        let p = r.shot(0.5, "after the fault");
        assert!(p.took < bound, "{what}: picture {i} after it took {:?}", p.took);
        if differing(&p.rgba, &reference.rgba) == 0 {
            whole = Some(i);
            break;
        }
    }
    assert!(whole.is_some(), "{what}: the fine models were not drawn in full within six pictures after the fault");
    let mut again = false;
    for _ in 0..40 {
        let p = r.shot(0.5, "later");
        if p.lists == FineLists::Aside && p.meter.is_some() {
            again = true;
            break;
        }
    }
    assert!(again, "{what}: the lister was never tried again (the static list stayed on the picture thread)");
    assert!(gpu(&r.d).take_errors().is_empty());
}

/// **Requirement 6c, a stall**: the lister held past `STALL` while a cut needs the books.
#[test]
fn a_stalled_list_is_a_bounded_fault_and_the_lister_is_tried_again() {
    fault_case(false);
}

/// **Requirement 6c, a panic**: the lister's job panics while a cut needs the books.
#[test]
fn a_panicking_list_is_a_bounded_fault_and_the_lister_is_tried_again() {
    fault_case(true);
}

/// A vine plan that sets nothing, its lent records handed back (as the vines' tests make).
fn empty_plan(job: VineJob) -> VinePlan {
    VinePlan { made_at: job.made_at, picked: Some(Picked::default()), uploads: job.uploads, counts: Counts::default(),
        frames: 1, pending: false, settled: true, elapsed: Duration::ZERO }
}

/// **Requirement 7: a vine job of any length does not delay a fine job.** The vines chosen on
/// a lister whose vine jobs can be held by a gate (the fine lists given that lister, as the
/// sink shares it today); a camera move sends a vine job, held running. Meanwhile, at rest,
/// within 1.5 s (under `STALL`, and many fine jobs long) a static list from the
/// lister is installed (a picture drawing a lister's list of age 0), while the vine job is
/// still held; no fine fault. Hooks: `Lister::spawn_with`, `VineAside::with_lister`, the sink
/// adopting the vines' lister for its fine lists when they are switched on, the meter.
#[test]
fn a_held_vine_job_does_not_delay_a_fine_job() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let live = walled();
    let mut r = Rig::new(false, true, &live);
    let _ = r.settle("the wall");
    let holding = Arc::new(AtomicBool::new(false));
    let (vine_started, vine_wait) = mpsc::channel::<()>();
    let (release, held) = mpsc::channel::<()>();
    let held = Arc::new(Mutex::new(held));
    let lister = Lister::spawn_with({
        let holding = holding.clone();
        move || -> VineRun {
            let (holding, started, held) = (holding.clone(), vine_started.clone(), held.clone());
            Box::new(move |job| {
                if holding.load(Ordering::SeqCst) {
                    let _ = started.send(());
                    let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(30));
                }
                empty_plan(job)
            })
        }
    }).unwrap();
    with_state(&r.d, |st| st.sink.vine_aside = Some(VineAside::with_lister(lister)));
    r.d.host.free_set_fine_lists(true);
    // The switch is taken by the next picture drawn.
    let _ = r.shot(DT, "the switch to the lister");
    let _ = r.settle("the wall, both on the lister");
    assert_eq!(r.lists(), FineLists::Aside, "fixture: the static list is made on the lister");
    holding.store(true, Ordering::SeqCst);
    let mut cam = camera();
    let mut started = None;
    for _ in 0..6 {
        cam.orbit(0.5, 0.0);
        r.d.host.free_place(cam);
        let _ = r.shot(DT, "a move sending a vine job");
        if vine_wait.recv_timeout(Duration::from_secs(1)).is_ok() {
            started = Some(Instant::now());
            break;
        }
    }
    let at = started.expect("fixture: no vine job was sent and started in six moving pictures");
    // A list counts only if it was asked after the vine job started (its age is less than the
    // time since): one asked before may have run ahead of the vine job.
    let mut installed = None;
    while at.elapsed() < Duration::from_millis(1500) {
        let shot_at = Instant::now();
        let p = r.shot(DT, "at rest, the vine job held");
        let m = p.meter.unwrap_or_else(|| panic!("the static list left the lister while a vine job ran: {p:?}"));
        assert_eq!(m.faults, 0, "a fine fault while a vine job ran: {p:?}");
        if !m.sync && m.list_age_pics == 0 && m.list_age_ms < shot_at.saturating_duration_since(at).as_secs_f64() * 1e3 {
            installed = Some(at.elapsed());
            break;
        }
    }
    drop(release);
    eprintln!("a static list installed {installed:?} after the vine job was held");
    assert!(installed.is_some(), "no static list from the lister was installed in 1.5 s while a vine job was held running");
    assert!(gpu(&r.d).take_errors().is_empty());
}
