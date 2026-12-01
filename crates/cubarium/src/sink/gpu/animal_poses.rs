//! Complete animal samples. A world owns one interner and pose history. The session
//! replaces the waiting roster, the worker replaces the newest pair, and the presenter
//! alone consumes model ranges and advances FigureTrack.
use super::{PackLane, meter_on};
use crate::voxel::{Lighting, VoxelConfig, animal::Animals, figure::{self, FigureModels, RigDraw, Spec}, model::ModelLibrary};
use cubarium_voxel::{Config, Ledger, Material, TICK_HZ, VoxelView};
use cubarium_voxel_fauna::{Animal, FaunaConfig, FaunaView};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

type Emitters = Arc<[([u32; 3], [f32; 3])]>;

// The timestamp is taken on the simulation thread, before either lane can stall.
struct Input {
    sequence: u64,
    at: Instant,
    tick: u64,
    animals: Vec<Animal>,
    config: FaunaConfig,
    /// EDITOR-VANISH: posted with the world not running ([`Sample::still`]).
    still: bool,
}

impl Input {
    fn capture(sequence: u64, tick: u64, fauna: FaunaView<'_>, still: bool) -> Self {
        Self { sequence, tick, at: Instant::now(), animals: fauna.animals.to_vec(), config: fauna.config.clone(), still }
    }
}

#[cfg_attr(test, derive(Clone))]
pub(super) struct Sample {
    pub generation: u64,
    pub sequence: u64,
    pub tick: u64,
    pub sim_s: f64,
    pub at: Instant,
    // The interner appends nonempty models. Its cell count identifies the revision
    // and the exact cumulative prefix a presenter must have installed.
    pub revision: usize,
    pub models: Arc<FigureModels>,
    pub specs: Vec<Spec>,
    pub fine: Vec<super::super::FineAnimal>,
    pub emitters: Emitters,
    /// EDITOR-VANISH: every change since the sample before was made with the world not
    /// running: the figures it drops or adds leave or come at once
    /// ([`FigureTrack::push_as`](figure::FigureTrack::push_as)).
    pub still: bool,
}

pub(super) struct Producer {
    history: Animals,
    lib: Option<Arc<ModelLibrary>>,
    models: FigureModels,
    published_models: Arc<FigureModels>,
    // The pose builder reads only voxel scale and tick. Use a one-cell view so the
    // history never allocates a world-sized stamp grid or borrows simulation terrain.
    pose_space: Config,
    dims: (u32, u32, u32, bool),
}

impl Producer {
    pub fn new(cfg: &VoxelConfig, world: &Config, lib: Option<Arc<ModelLibrary>>) -> Self {
        let mut history = Animals::empty(1, 1, 1);
        history.set_emission(cfg.lighting == Lighting::Lit && cfg.light.emission);
        history.set_hunker_s(cfg.hunker_s);
        history.set_idle_actions(cfg.figures.idle.clone());
        history.set_meal_flash(cfg.meal_flash);
        history.set_condition_fade_s(cfg.light.colour_fade_s);
        let mut models = FigureModels::default();
        models.set_rig_drawn(cfg.figures.rig != RigDraw::Off);
        Self {
            history, lib, published_models: Arc::new(models.clone()), models,
            pose_space: Config { width: 1, height: 1, depth: 1, ..world.clone() },
            dims: (world.width, world.height, world.depth, world.wrap().wrap_z),
        }
    }

    pub fn initial(&mut self, tick: u64, fauna: FaunaView<'_>) -> Sample {
        self.build(0, 1, tick, Instant::now(), fauna)
    }

    fn build(&mut self, generation: u64, sequence: u64, tick: u64, at: Instant, fauna: FaunaView<'_>) -> Sample {
        let ledger = Ledger::default();
        let mut view = VoxelView::of_terrain(&self.pose_space, &[Material::Air], &ledger);
        view.tick = tick;
        self.history.rebuild_without_living(&view, fauna);
        let mut specs = Vec::new();
        figure::specs(&self.history, &view, fauna, self.lib.as_deref(), &Default::default(), &mut self.models, &mut specs);
        let revision = self.models.voxels().len();
        if revision != self.published_models.voxels().len() {
            self.published_models = Arc::new(self.models.clone());
        }
        let mut fine = Vec::new();
        super::super::fine_animals(fauna, self.lib.as_deref(), &mut fine);
        let (w, h, d, wrap_z) = self.dims;
        let emitters = figure::emitters_in(&self.models, &specs, w, h, d, wrap_z)
            .into_iter().map(|((x, y, z), rgb)| ([x, y, z], rgb)).collect();
        Sample {
            generation, sequence, at, tick, sim_s: tick as f64 / f64::from(TICK_HZ),
            revision, models: self.published_models.clone(), specs, fine, emitters, still: false,
        }
    }
}

/// **The pose hand-off** between the worker and the presenter (EDITOR-VANISH-FIX2): the
/// samples a presenter may still need, oldest first, compacted as they come.
///
/// A still sample's flag is true only against the sample published just before it (its
/// predecessor), so the presenter may draw its changes at once only from its predecessor's
/// world. The queue therefore never drops a still sample's predecessor before the presenter
/// has played it, and hands samples over in order, at most two a frame (the newest waits a
/// frame when more are due). What it may drop: a sample replaced at its tick by one of the
/// same kind (both running or both still: their changes compose), the oldest of three
/// running samples in a row (running changes compose and every departure in them fades), and
/// what the presenter has played (it says so each frame, [`Pair::after`]), the newest two
/// aside. So whatever posts land between two frames, what left while the world ran fades,
/// what a paused edit removed or added shows at once, and no sample plays twice or out of
/// order. A presenter that stops asking keeps at most [`HELD`] samples: past that the oldest
/// go, and with them the edits that followed them, whose changes then reach it inside a
/// running change and fade.
#[derive(Default)]
pub(super) struct Pair {
    generation: u64,
    queue: std::collections::VecDeque<Arc<Sample>>,
    /// The newest sequence the presenter of this world said it played ([`Pair::after`]).
    played: std::cell::Cell<u64>,
    /// The queue's newest sample (its back), kept beside it for the tests that edit it.
    newest: Option<Arc<Sample>>,
}

/// The samples [`Pair`] holds at most for a presenter that stops asking.
const HELD: usize = 16;

impl Pair {
    pub fn reset(&mut self, generation: u64, initial: Option<Sample>) {
        *self = Self { generation, ..Default::default() };
        if let Some(mut initial) = initial {
            initial.generation = generation;
            self.publish(initial);
        }
    }

    fn publish(&mut self, sample: Sample) {
        if self.generation != sample.generation || self.queue.back().is_some_and(|s| s.sequence >= sample.sequence) {
            return;
        }
        sample.meter("pose_published", 0);
        // A sample at the newest one's tick replaces it only when both ran or both are still
        // (EDITOR-VANISH): a still one never replaces a running one, nor a running one a
        // still one, so a presenter that has not played the first plays both, in order.
        if self.queue.back().is_some_and(|s| s.tick == sample.tick && s.still == sample.still) {
            self.queue.pop_back();
        }
        self.queue.push_back(Arc::new(sample));
        let n = self.queue.len();
        if n >= 3 && self.queue.range(n - 3..).all(|s| !s.still) {
            self.queue.remove(n - 3);
        }
        let played = self.played.get();
        while self.queue.len() > 2 && self.queue.front().is_some_and(|s| s.sequence <= played) {
            self.queue.pop_front();
        }
        while self.queue.len() > HELD {
            self.queue.pop_front();
            while self.queue.len() > 2 && self.queue.front().is_some_and(|s| s.still) {
                self.queue.pop_front();
            }
        }
        self.newest = self.queue.back().cloned();
    }

    /// The presenter's call each frame, `sequence` the last sample it played: the samples
    /// of world `generation` after it, oldest first and at most two, the newest last
    /// ([`None`, newest] when one); more due wait for the next call.
    pub fn after(&self, generation: u64, sequence: u64) -> [Option<Arc<Sample>>; 2] {
        if generation == self.generation {
            self.played.set(self.played.get().max(sequence));
        }
        let mut due = self.queue.iter().filter(|s| s.generation == generation && s.sequence > sequence);
        match (due.next(), due.next()) {
            (None, _) => [None, None],
            (Some(a), None) => [None, Some(a.clone())],
            (Some(a), Some(b)) => [Some(a.clone()), Some(b.clone())],
        }
    }
}

pub(super) struct Worker {
    lane: Arc<PackLane<Input>>,
    handle: Option<JoinHandle<()>>,
    generation: u64,
    sequence: u64,
}

impl Worker {
    pub fn start(mut producer: Producer, generation: u64, output: Arc<Mutex<Pair>>) -> std::io::Result<Self> {
        let lane = Arc::new(PackLane::<Input>::default());
        let input = lane.clone();
        let handle = std::thread::Builder::new().name("cubarium-animal-poses".into()).spawn(move || {
            loop {
                let mut pending = input.moved.wait_while(input.lock(), |l| !l.quit && l.posted.is_none())
                    .unwrap_or_else(|e| e.into_inner());
                if pending.quit { break; }
                let roster = pending.posted.take().expect("a posted pose roster");
                drop(pending);
                let fauna = FaunaView {
                    tick: roster.tick, config: &roster.config, animals: &roster.animals,
                    clutches: &[], larvae: &cubarium_voxel_fauna::larva::NO_LARVAE,
                    ledger: &Default::default(), colony_events: &[],
                };
                let mut sample = producer.build(generation, roster.sequence, roster.tick, roster.at, fauna);
                sample.still = roster.still;
                output.lock().unwrap_or_else(|e| e.into_inner()).publish(sample);
            }
        })?;
        Ok(Self { lane, handle: Some(handle), generation, sequence: 1 })
    }

    /// `still`: EDITOR-VANISH, posted with the world not running. A roster it replaces before
    /// the worker took it that was not still makes this one not still either (its changes
    /// were made while the world ran, and a figure that left then fades as it does today).
    pub fn post(&mut self, generation: u64, tick: u64, fauna: FaunaView<'_>, still: bool) {
        if self.generation != generation { return; }
        self.sequence += 1;
        let mut input = Input::capture(self.sequence, tick, fauna, still);
        if let Some(waiting) = &self.lane.lock().posted {
            input.still &= waiting.still;
        }
        let at = input.at;
        self.lane.post(input);
        if meter_on() {
            super::meter_event("pose_post", at.elapsed().as_secs_f64() * 1000.0, 0.0);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.lane.quit();
        if let Some(worker) = self.handle.take() {
            let _ = worker.join();
        }
    }
}

impl Sample {
    pub fn meter(&self, event: &str, skipped: u64) {
        if meter_on() {
            let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            eprintln!("RENDER_METER {}", serde_json::json!({
                "event":event,"wall_s":wall_s,"generation":self.generation,"seq":self.sequence,
                "tick":self.tick,"age_ms":self.at.elapsed().as_secs_f64()*1000.0,"skipped":skipped
            }));
        }
    }
}

// Track::frame samples one interval behind its argument. Stop exactly at the
// newest endpoint when the next sample is late.
#[derive(Default)]
pub(super) struct Playback {
    pub latest: Option<Arc<Sample>>,
    span: f64,
    at: Option<Instant>,
    drawn: f64,
    moving_id: Option<u64>,
}

impl Playback {
    pub fn sequence(&self) -> u64 { self.latest.as_ref().map_or(0, |s| s.sequence) }

    pub fn apply(&mut self, sample: Arc<Sample>, paused: bool) {
        if let Some(old) = &self.latest && sample.tick != old.tick {
            self.span = sample.tick.saturating_sub(old.tick) as f64;
        }
        if meter_on() {
            if let Some(old) = &self.latest {
                let positions: rustc_hash::FxHashMap<_, _> = old.specs.iter().map(|s| (s.key, s.pos)).collect();
                let mut moving = sample.specs.iter().filter(|s| s.key.1 == 0 && positions.get(&s.key).is_some_and(|p| *p != s.pos));
                let keep = self.moving_id.filter(|id| moving.clone().any(|s| s.key.0 == *id));
                self.moving_id = keep.or_else(|| moving.next().map(|s| s.key.0));
            }
        }
        self.drawn = sample.tick as f64 + if paused { self.span } else { 0.0 };
        self.at = Some(sample.at);
        sample.meter("pose_applied", sample.sequence - self.sequence() - 1);
        self.latest = Some(sample);
    }

    pub fn meter_draw(&self, figures: &figure::FigurePick, world_upload_bytes: u64) {
        if !meter_on() { return; }
        let Some(s) = &self.latest else { return };
        let mover = self.moving_id.and_then(|id| figures.figures.iter().find(|f| f.id == id));
        let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        eprintln!("RENDER_METER {}", serde_json::json!({
            "event":"pose_draw","wall_s":wall_s,"generation":s.generation,"seq":s.sequence,"tick":s.tick,
            "age_ms":s.at.elapsed().as_secs_f64()*1000.0,"moving_id":mover.map(|f| f.id),
            "position":mover.map(|f| f.pos),"world_upload_bytes":world_upload_bytes
        }));
    }

    pub fn time(&mut self, now: Instant, tps: f64) -> Option<f64> {
        let s = self.latest.as_ref()?;
        let elapsed = now.saturating_duration_since(self.at.replace(now).unwrap_or(now)).as_secs_f64();
        self.drawn = (self.drawn + tps * elapsed).min(s.tick as f64 + self.span);
        Some(self.drawn)
    }
}

// Let hosted tests schedule a pose build and publication on one thread.
#[cfg(test)]
impl Producer {
    pub(super) fn publish_test_edit(&mut self, output: &Mutex<Pair>, generation: u64, tick: u64, fauna: FaunaView<'_>) {
        let mut sample = self.build(generation, 2, tick, Instant::now(), fauna);
        sample.still = true;
        output.lock().unwrap().publish(sample);
    }
}

#[cfg(test)]
#[path = "tests/animal_poses_independent.rs"]
mod independent;

#[cfg(test)]
#[path = "tests/animal_poses_handoff.rs"]
mod handoff;

#[cfg(test)]
#[path = "tests/animal_poses_vanish_queue.rs"]
mod vanish_queue;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::gpu::voxel::encode::tests::{Rig, config};
    use crate::voxel::figure::{FigureConfig, FigureTrack, Movement};
    use std::time::Duration;

    #[test]
    fn twenty_samples_reach_sixty_draws_with_the_world_lane_held() {
        let c = config(cubarium_voxel::Topology::Ring);
        let rig = Rig::new(&c);
        let mut producer = Producer::new(&VoxelConfig::default(), &c, None);
        let cfg = FigureConfig { movement: Movement::Smooth, subpixel: true, ..Default::default() };
        let mut track = FigureTrack::new(cfg, c.width);
        let mut play = Playback::default();
        let mut pair = Pair::default();
        let start = Instant::now();
        let mut roster = rig.fauna.view().animals.to_vec();
        let mut make = |tick, x: f64| {
            roster[0].pose.x = x * c.voxel_m;
            let fauna = FaunaView { animals: &roster, ..rig.fauna.view() };
            producer.build(9, tick + 1, tick, start + Duration::from_secs_f64(tick as f64 / 20.0), fauna)
        };
        pair.reset(9, Some(make(0, 1.0)));
        let mut applied = 0;
        let mut pictures = Vec::new();
        for tick in 0..=20 {
            if tick > 0 { pair.publish(make(tick, 1.0 + tick as f64)); }
            for s in pair.after(9, play.sequence()).into_iter().flatten() {
                track.push(s.tick, &s.specs, s.sim_s);
                play.apply(s, false);
                applied += 1;
            }
            if tick == 0 { continue; }
            for frame in 0..3 {
                let at = start + Duration::from_secs_f64((tick * 3 + frame) as f64 / 60.0);
                let t = play.time(at, 20.0).unwrap();
                let models = &play.latest.as_ref().unwrap().models;
                let (_, picks) = track.frame(t, None, models);
                let x = picks[0].pos[0];
                assert!((x - (tick as f32 + frame as f32 / 3.0)).abs() < 1e-4);
                pictures.push(x);
            }
        }
        assert_eq!(applied - 1, 20);
        assert_eq!(pictures.len(), 60);
        assert!(pictures.windows(2).all(|p| p[1] > p[0]));
        let end = play.time(start + Duration::from_secs(3), 20.0).unwrap();
        assert_eq!(end, 21.0);
        assert_eq!(play.time(start + Duration::from_secs(4), 80.0), Some(end));
        assert_eq!(track.frame(end, None, &play.latest.unwrap().models).1[0].pos[0], 21.0);
    }

    #[test]
    fn a_stalled_reader_gets_the_last_two_ticks_and_the_paused_edit() {
        let c = config(cubarium_voxel::Topology::Torus);
        let rig = Rig::new(&c);
        let mut p = Producer::new(&VoxelConfig::default(), &c, None);
        let mut pair = Pair::default();
        let mut sample = |seq, tick| p.build(1, seq, tick, Instant::now(), rig.fauna.view());
        pair.reset(1, Some(sample(1, 3)));
        for seq in 2..6 { pair.publish(sample(seq, seq + 2)); }
        let mut edit = sample(6, 7);
        edit.specs[0].pos[0] = 12.25;
        pair.publish(edit);
        let [Some(a), Some(b)] = pair.after(1, 0) else { panic!("two distinct ticks") };
        assert_eq!((a.sequence, b.sequence, a.tick, b.tick), (4, 6, 6, 7));
        assert!(Arc::ptr_eq(&a.models, &b.models));
        let mut play = Playback::default();
        let mut track = FigureTrack::new(FigureConfig::default(), c.width).wrapping_z(Some(c.depth));
        for s in [a, b] {
            track.push(s.tick, &s.specs, s.sim_s);
            play.apply(s, true);
        }
        let held = play.time(Instant::now(), 0.0).unwrap();
        assert_eq!(track.frame(held, None, &play.latest.unwrap().models).1[0].pos[0], 12.25);
        pair.reset(0, None);
        pair.publish(sample(7, 8));
        assert!(pair.after(1, 0).iter().all(Option::is_none));
        pair.reset(2, Some(sample(1, 7)));
        pair.publish(sample(8, 9));
        let [None, Some(first)] = pair.after(2, 0) else { panic!("only the new world's sample") };
        assert_eq!((first.generation, first.sequence, first.tick), (2, 1, 7));
    }
    #[test]
    fn a_late_reader_has_the_models_and_light_of_a_new_secondary_figure() {
        use cubarium_voxel_fauna::{Founder, State};

        let c = Config { voxel_m: 0.25, ..config(cubarium_voxel::Topology::Torus) };
        let rig = Rig::new(&c);
        let mut cfg = VoxelConfig { lighting: Lighting::Lit, ..Default::default() };
        cfg.light.emission = true;
        let library = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
        let mut p = Producer::new(&cfg, &c, Some(Arc::new(library)));
        let first = p.initial(0, rig.fauna.view());
        let initial_cells = first.models.voxels();
        let mut pair = Pair::default();
        pair.reset(9, Some(first));
        let view = rig.fauna.view();
        let mut roster = view.animals.to_vec();
        let id = roster[0].id;
        roster[0].founder = Some(Founder::Lanternjaw);
        roster[0].founder_state.lure = 1.0;
        roster[0].state = State::Walking;
        for tick in 1..=3 {
            roster[0].pose.x = (c.width as f64 - 2.5 + tick as f64).rem_euclid(c.width as f64) * c.voxel_m;
            roster[0].pose.z = (c.depth as f64 - 2.5 + tick as f64).rem_euclid(c.depth as f64) * c.voxel_m;
            let fauna = FaunaView { animals: &roster, ..view };
            pair.publish(p.build(9, tick + 1, tick, Instant::now(), fauna));
        }
        let [Some(a), Some(b)] = pair.after(9, 1) else { panic!("latest two ticks") };
        assert_eq!((a.tick, b.tick), (2, 3));
        assert!(b.revision > initial_cells.len());
        assert_eq!(&b.models.voxels()[..initial_cells.len()], initial_cells.as_slice());
        assert!(b.specs.iter().any(|s| s.key == (id, 1)));
        assert!(!b.emitters.is_empty());
        let mut track = FigureTrack::new(FigureConfig::default(), c.width).wrapping_z(Some(c.depth));
        for s in [&a, &b] { track.push(s.tick, &s.specs, s.sim_s); }
        let (_, picks) = track.frame(3.5, None, &b.models);
        assert_eq!(picks.len(), 2);
        for f in picks {
            assert_eq!(f.id, id);
            assert_eq!([f.pos[0], f.pos[2]], [c.width as f32, c.depth as f32]);
            assert!(f.first as usize + f.count as usize <= b.revision);
        }
    }

    #[test]
    fn a_pose_only_edit_draws_and_picks_without_a_world_upload() {
        use super::super::{Hosted, HostedOptions, warm};
        use cubarium_gpu::wgpu_backend::render_core::{CoreLook, Primary};

        if crate::sink::gpu::open_device().is_err() { return; }
        let c = config(cubarium_voxel::Topology::Ring);
        let rig = Rig::new(&c);
        let manifest = crate::manifest_dir();
        let mut host = Hosted::new(HostedOptions {
            config: manifest.join("voxel.example.toml"), root: manifest.join("../.."),
            screen: (96, 64), fps: 60.0, highlight_mix: 0.4,
        }).unwrap();
        host.shared.shutdown();
        let shared = Arc::get_mut(&mut host.shared).unwrap();
        shared.quit.store(false, std::sync::atomic::Ordering::SeqCst);
        shared.packing.store(true, std::sync::atomic::Ordering::SeqCst);
        shared.cfg = VoxelConfig {
            lighting: Lighting::Lit, textures: false, vine_tiles: false, px_per_voxel: 4, ..Default::default()
        };
        // No pack worker: the original installation is the only world version available.
        let mut hook = host.hook();
        let tick = rig.world.tick();
        let paused = cubarium_session::HookClock { tick, stepped: 0, speed: 1.0, paused: true };
        hook.installed(&rig.world, &rig.flora, &rig.fauna, paused);
        assert!(host.error().is_none(), "{:?}", host.error());
        host.set_free(true);
        host.free_set_look(CoreLook { primary: Primary::Ray, ..Default::default() });
        host.free_set_sync(true);
        host.shared.present(true).unwrap();
        if let Some((gpu, layout, params)) = host.shared.core_job.lock().unwrap().take() {
            warm::build_core(&gpu, &layout, &params);
        }
        for _ in 0..4 { host.shared.present(true).unwrap(); }
        let before = {
            let guard = host.shared.sink.lock().unwrap();
            let st = guard.as_ref().unwrap();
            assert!(st.sink.frames > 0, "the installed world drew");
            assert_eq!(st.sink.split().unwrap().adopted, 0);
            eprintln!("pose-only draw on {}", st.sink.gpu.adapter.get_info().name);
            (st.sink.frames, st.sink.renderer.upload_totals(), st.sink.feed_world.as_ref().unwrap().applied)
        };
        let mut pair = host.shared.poses.lock().unwrap();
        let mut edit = (**pair.newest.as_ref().unwrap()).clone();
        edit.sequence += 1;
        edit.specs[0].pos[0] += 2.0;
        let expected = (edit.specs[0].key.0, edit.specs[0].pos[0] as f32);
        pair.publish(edit);
        drop(pair);
        host.shared.present(true).unwrap();
        let guard = host.shared.sink.lock().unwrap();
        let st = guard.as_ref().unwrap();
        assert_eq!(st.sink.frames, before.0 + 1);
        assert_eq!(st.sink.renderer.upload_totals(), before.1);
        assert_eq!(st.sink.feed_world.as_ref().unwrap().applied, before.2);
        assert_eq!(st.sink.split().unwrap().adopted, 0);
        let (tag, _) = st.free_figures.back().unwrap();
        let drawn = st.figures_at(*tag).unwrap();
        assert!(st.figures_at(tag.wrapping_sub(super::super::FREE_FIGURES as u64 + 1)).is_none());
        let picked = drawn.figures.iter().find(|f| f.id == expected.0).unwrap();
        assert_eq!(picked.pos[0], expected.1);
    }

}
