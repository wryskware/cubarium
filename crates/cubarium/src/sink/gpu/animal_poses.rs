//! Complete animal samples. A world owns one interner and pose history. The session
//! posts the latest roster, the worker publishes a bounded queue, and the presenter
//! alone consumes model ranges and advances FigureTrack.
use super::{PackLane, meter_on};
use crate::voxel::{Lighting, VoxelConfig, animal::Animals, figure::{self, FigureModels, RigDraw, Spec}, model::ModelLibrary};
use cubarium_voxel::{Config, Ledger, Material, TICK_HZ, VoxelView};
use cubarium_voxel_fauna::{Animal, FaunaConfig, FaunaView, Remains};
use rustc_hash::{FxHashMap, FxHashSet};
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

type Emitters = Arc<[([u32; 3], [f32; 3])]>;
type FigureKey = (u64, u8);

#[derive(Clone, Copy)]
struct Edge {
    tick: u64,
    still: bool,
    arrived: bool,
}

#[derive(Clone, Copy)]
struct Change {
    first_arrived: bool,
    last: Edge,
    removed_while_still: bool,
}

#[derive(Clone, Default)]
struct Changes<K>(FxHashMap<K, Change>);

impl<K: Copy + Eq + Hash> Changes<K> {
    fn between(before: &FxHashSet<K>, after: &FxHashSet<K>, tick: u64, still: bool) -> Self {
        let mut changes = FxHashMap::default();
        for (keys, arrived) in [(before.difference(after), false), (after.difference(before), true)] {
            for &key in keys {
                let edge = Edge { tick, still, arrived };
                changes.insert(key, Change { first_arrived: arrived, last: edge, removed_while_still: !arrived && still });
            }
        }
        Self(changes)
    }

    /// A discarded roster contributes each figure's own arrival or departure to the
    /// surviving roster, with its original clock and mode; an entirely unseen life can
    /// be elided. Space is bounded by the endpoint rosters and figures the reader can
    /// still draw, including departures whose fade is already in progress.
    fn prepend(&mut self, mut earlier: Self, observable: impl Fn(K) -> bool) {
        for (key, later) in self.0.drain() {
            if let Some(change) = earlier.0.get_mut(&key) {
                change.last = later.last;
                change.removed_while_still |= later.removed_while_still;
            } else {
                earlier.0.insert(key, later);
            }
        }
        earlier.0.retain(|&key, change| !change.first_arrived || change.last.arrived || observable(key));
        *self = earlier;
    }
}

// The timestamp is taken on the simulation thread, before either lane can stall.
struct Input {
    sequence: u64,
    at: Instant,
    tick: u64,
    animals: Vec<Animal>,
    /// REMAINS-MODEL: the dead bodies, drawn as figures too ([`figure::remains_specs`]).
    remains: Vec<Remains>,
    config: FaunaConfig,
    /// VEILHOUND-DISPLAY: the bodies at a meeting's display, ascending
    /// ([`FaunaView::displaying_ids`]).
    displaying: Vec<u64>,
    still: bool,
    changes: Changes<u64>,
}

impl Input {
    fn capture(sequence: u64, tick: u64, fauna: FaunaView<'_>, still: bool, previous: &mut FxHashSet<u64>) -> Self {
        let at = Instant::now();
        let ids = fauna.animals.iter().map(|a| a.id).collect();
        let changes = Changes::between(previous, &ids, tick, still);
        *previous = ids;
        let mut displaying = Vec::new();
        fauna.displaying_ids(&mut displaying);
        Self {
            sequence, tick, at, animals: fauna.animals.to_vec(), remains: fauna.remains.to_vec(),
            config: fauna.config.clone(), displaying, still, changes,
        }
    }
}

#[derive(Clone)]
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
    /// Mode of the post itself. A coalesced change carries the mode of its own post.
    pub still: bool,
    changes: Changes<FigureKey>,
    animal_changes: Changes<u64>,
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
    initial_ids: FxHashSet<u64>,
}

impl Producer {
    pub fn new(cfg: &VoxelConfig, world: &Config, lib: Option<Arc<ModelLibrary>>) -> Self {
        let mut history = Animals::empty(1, 1, 1);
        history.set_emission(cfg.lighting == Lighting::Lit && cfg.light.emission);
        history.set_hunker_s(cfg.hunker_s);
        history.set_idle_actions(cfg.figures.idle.clone());
        history.set_meal_flash(cfg.meal_flash);
        history.set_condition_fade_s(cfg.light.colour_fade_s);
        history.set_remains_look(cfg.render.remains);
        let mut models = FigureModels::default();
        models.set_rig_drawn(cfg.figures.rig != RigDraw::Off);
        Self {
            history, lib, published_models: Arc::new(models.clone()), models,
            pose_space: Config { width: 1, height: 1, depth: 1, ..world.clone() },
            dims: (world.width, world.height, world.depth, world.wrap().wrap_z),
            initial_ids: FxHashSet::default(),
        }
    }

    pub fn initial(&mut self, tick: u64, fauna: FaunaView<'_>) -> Sample {
        self.initial_ids = fauna.animals.iter().map(|a| a.id).collect();
        self.build(0, 1, tick, Instant::now(), fauna)
    }

    fn build_input(&mut self, generation: u64, roster: Input) -> Sample {
        let fauna = FaunaView {
            tick: roster.tick, config: &roster.config, animals: &roster.animals,
            clutches: &[], larvae: &cubarium_voxel_fauna::larva::NO_LARVAE, remains: &roster.remains,
            // RS-SEAMS: the rimling's pods reach the presenter with the drawing package.
            pods: &cubarium_voxel_fauna::pods::NO_PODS, eggs: &cubarium_voxel_fauna::rimling_eggs::NO_EGGS,
            ledger: &Default::default(), colony_events: &[],
            displays: cubarium_voxel_fauna::Displays::Ids(&roster.displaying),
        };
        let mut sample = self.build(generation, roster.sequence, roster.tick, roster.at, fauna);
        sample.still = roster.still;
        sample.animal_changes = roster.changes;
        sample
    }

    fn build(&mut self, generation: u64, sequence: u64, tick: u64, at: Instant, fauna: FaunaView<'_>) -> Sample {
        let ledger = Ledger::default();
        let mut view = VoxelView::of_terrain(&self.pose_space, &[Material::Air], &ledger);
        view.tick = tick;
        self.history.rebuild_without_living(&view, fauna);
        let mut specs = Vec::new();
        figure::specs(&self.history, &view, fauna, self.lib.as_deref(), &Default::default(), &mut self.models, &mut specs);
        let look = self.history.remains_look();
        let emission = self.history.emission_on();
        figure::remains_specs(&fauna, self.lib.as_deref(), view.config.voxel_m, &look, emission, &mut self.models, &mut specs);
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
            changes: Changes::default(), animal_changes: Changes::default(),
        }
    }
}

/// **The pose hand-off** between the worker and the presenter (EDITOR-VANISH-FIX2): the
/// samples a presenter may still need, oldest first, compacted as they come.
///
/// Up to two samples are handed out in order each frame. Keep the two interpolation
/// endpoints and protect the samples being staged until the next request. Fold each
/// other unplayed sample that is dropped into its successor.
#[derive(Default)]
pub(super) struct Pair {
    generation: u64,
    queue: std::collections::VecDeque<Arc<Sample>>,
    /// The newest sequence the presenter of this world said it played ([`Pair::after`]).
    played: std::cell::Cell<u64>,
    offered: std::cell::Cell<[u64; 2]>,
    drawn: FxHashSet<FigureKey>,
    /// The queue's newest sample (its back), kept beside it for the tests that edit it.
    #[cfg(test)]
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
        self.publish_with_limit(sample, HELD);
    }

    fn publish_with_limit(&mut self, mut sample: Sample, limit: usize) {
        if self.generation != sample.generation || self.queue.back().is_some_and(|s| s.sequence >= sample.sequence) {
            return;
        }
        sample.meter("pose_published", 0);
        if let Some(previous) = self.queue.back() {
            sample.record_changes(previous, self.observable());
        }
        let merge = self.queue.back().is_some_and(|s| {
            s.tick == sample.tick && s.still == sample.still && !self.offered.get().contains(&s.sequence)
        });
        self.queue.push_back(Arc::new(sample));
        if merge {
            self.compact(self.queue.len() - 2);
        }
        let n = self.queue.len();
        if n >= 3 && self.queue.range(n - 3..).all(|s| !s.still)
            && !self.offered.get().contains(&self.queue[n - 3].sequence)
        {
            self.compact(n - 3);
        }
        let played = self.played.get();
        while self.queue.len() > 2 && self.queue.front().is_some_and(|s| s.sequence <= played) {
            self.queue.pop_front();
        }
        while self.queue.len() > limit {
            let oldest = self.queue.iter().position(|s| !self.offered.get().contains(&s.sequence))
                .expect("at most two samples are being staged");
            self.compact(oldest);
        }
        #[cfg(test)]
        {
            self.newest = self.queue.back().cloned();
        }
    }

    fn compact(&mut self, index: usize) {
        let discarded = self.queue.remove(index).expect("sample to compact");
        if discarded.sequence > self.played.get() {
            let earlier = Arc::try_unwrap(discarded).map_or_else(|s| s.changes.clone(), |s| s.changes);
            let mut changes = std::mem::take(&mut Arc::make_mut(&mut self.queue[index]).changes);
            let observable = std::cell::OnceCell::new();
            changes.prepend(earlier, |key| observable.get_or_init(|| self.observable().collect::<FxHashSet<_>>()).contains(&key));
            Arc::make_mut(&mut self.queue[index]).changes = changes;
        }
    }

    fn observable(&self) -> impl Iterator<Item = FigureKey> + '_ {
        self.drawn.iter().copied().chain(self.queue.iter().flat_map(|s| s.specs.iter().map(|s| s.key)))
    }

    pub fn note_drawn(&mut self, generation: u64, track: &figure::FigureTrack) {
        if self.generation == generation {
            self.drawn.clear();
            self.drawn.extend(track.drawn_keys());
        }
    }

    /// The presenter's call each frame, `sequence` the last sample it played: the samples
    /// of world `generation` after it, oldest first and at most two, the newest last
    /// ([`None`, newest] when one); more due wait for the next call.
    pub fn after(&self, generation: u64, sequence: u64) -> [Option<Arc<Sample>>; 2] {
        if generation == self.generation {
            self.played.set(self.played.get().max(sequence));
        }
        let mut due = self.queue.iter().filter(|s| s.generation == generation && s.sequence > sequence);
        let samples = match (due.next(), due.next()) {
            (None, _) => [None, None],
            (Some(a), None) => [None, Some(a.clone())],
            (Some(a), Some(b)) => [Some(a.clone()), Some(b.clone())],
        };
        if generation == self.generation {
            self.offered.set(samples.each_ref().map(|s| s.as_ref().map_or(0, |s| s.sequence)));
        }
        samples
    }
}

pub(super) struct Worker {
    lane: Arc<PackLane<Input>>,
    output: Arc<Mutex<Pair>>,
    handle: Option<JoinHandle<()>>,
    generation: u64,
    sequence: u64,
    previous_ids: FxHashSet<u64>,
}

impl Worker {
    pub fn start(mut producer: Producer, generation: u64, output: Arc<Mutex<Pair>>) -> std::io::Result<Self> {
        let lane = Arc::new(PackLane::<Input>::default());
        let input = lane.clone();
        let published = output.clone();
        let previous_ids = std::mem::take(&mut producer.initial_ids);
        let handle = std::thread::Builder::new().name("cubarium-animal-poses".into()).spawn(move || {
            loop {
                let mut pending = input.moved.wait_while(input.lock(), |l| !l.quit && l.posted.is_none())
                    .unwrap_or_else(|e| e.into_inner());
                if pending.quit { break; }
                let roster = pending.posted.take().expect("a posted pose roster");
                drop(pending);
                let sample = producer.build_input(generation, roster);
                published.lock().unwrap_or_else(|e| e.into_inner()).publish(sample);
            }
        })?;
        Ok(Self { lane, output, handle: Some(handle), generation, sequence: 1, previous_ids })
    }

    /// `still` marks an edit to a world that was paused when the roster changed.
    pub fn post(&mut self, generation: u64, tick: u64, fauna: FaunaView<'_>, still: bool) {
        if self.generation != generation { return; }
        self.sequence += 1;
        let mut input = Input::capture(self.sequence, tick, fauna, still, &mut self.previous_ids);
        let at = input.at;
        let mut lane = self.lane.lock();
        if lane.quit { return; }
        if let Some(waiting) = lane.posted.take() {
            let observable = std::cell::OnceCell::<FxHashSet<u64>>::new();
            input.changes.prepend(waiting.changes, |id| {
                observable.get_or_init(|| self.output.lock().unwrap_or_else(|e| e.into_inner())
                    .observable().map(|key| key.0).collect()).contains(&id)
            });
        }
        lane.posted = Some(input);
        drop(lane);
        self.lane.moved.notify_all();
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
    fn record_changes(&mut self, previous: &Self, observable: impl Iterator<Item = FigureKey>) {
        let before = previous.specs.iter().map(|s| s.key).collect::<FxHashSet<_>>();
        let after = self.specs.iter().map(|s| s.key).collect::<FxHashSet<_>>();
        self.changes = Changes::between(&before, &after, self.tick, self.still);
        let animal_changes = std::mem::take(&mut self.animal_changes);
        if animal_changes.0.is_empty() { return; }
        for key in before.union(&after).copied().chain(observable) {
            if let Some(&change) = animal_changes.0.get(&key.0)
                && change.last.arrived == after.contains(&key)
            {
                let first_arrived = if before.contains(&key) || after.contains(&key) {
                    !before.contains(&key)
                } else {
                    change.first_arrived
                };
                self.changes.0.insert(key, Change { first_arrived, ..change });
            }
        }
    }

    pub(super) fn play(&self, track: &mut figure::FigureTrack) {
        track.push_poses(self.tick, &self.specs, self.sim_s, self.still, |key| {
            self.changes.0.get(&key).map(|change| figure::RosterChange {
                at: change.last.tick as f64 / f64::from(TICK_HZ),
                still: change.last.still,
                reset: change.removed_while_still,
            })
        });
    }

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

// TESTS-DISPLAY: every route of a meeting's display agrees (independent pass).
#[cfg(test)]
#[path = "tests/veilhound_display_routes_indep_tests.rs"]
mod veilhound_display_routes_indep_tests;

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
        let mut host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(Hosted::new(HostedOptions {
            config: manifest.join("voxel.example.toml"), root: manifest.join("../.."),
            screen: (96, 64), fps: 60.0, highlight_mix: 0.4,
        }).unwrap());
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
