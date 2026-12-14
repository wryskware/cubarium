//! FINE-ASIDE (FINE-ASIDE P3): **the fine models' static list made on the lister.**
//!
//! In game terms: which plants, cover bricks and buildings are drawn at which detail is a list
//! the lister thread ([`super::lister`]) refreshes for a guard region round the newest camera;
//! every picture installs the newest finished list and draws it with its own camera. Animals
//! and the drone are still listed for each picture, for its poses.
//!
//! - The fine pass (`cubarium_gpu`'s `render_core::fine::aside`) holds the static books and
//!   lends them with each job; this side lends the sink's static step ([`StaticSide`]: the
//!   plant tracker, and the cover bricks' and buildings' instances made for the picture) with
//!   it, through the link ([`SinkLink`]) the pass calls.
//! - Owned data only crosses: a job is the books, the changes owed them (model puts with their
//!   bytes), the camera, sizes, switches, clock, guard and epoch, a clone of the sun map's
//!   frame, and the step with this picture's inputs ([`StaticInputs`]: the feed's plant
//!   publication, the cover and buildings instances). The answer is the recorded writes and
//!   the list, with the books and the step home.
//! - One job is out at a time (the books go with it), so the lister's newest-wins place never
//!   holds two. ASIDE-STALL: the fine lists have a lister thread of their own
//!   ([`Lister::spawn_fine`]), so no vine job delays one.
//! - ASIDE-STALL: a lister that died, panicked or held a job past [`STALL`] is a fault: the
//!   fine pass made afresh on the picture thread (the plant tracker made afresh when it was
//!   lost with the job, the models kept), and the lister tried again after [`COOL`]; after
//!   [`FAULTS`] faults the lists stay on the picture thread for the session, said once.
//! - `CUBARIUM_FINE_LISTS=sync|aside` overrides the caller's choice ([`FineLists::resolve`]).
use super::lister::{GuardTrack, Lister, ListerGone};
use super::{PlantSlot, SinkTarget, VoxelGpuSink};
use crate::voxel::fine_plants::{FinePlants, Stats, Timing};
use cubarium_gpu::wgpu_backend::render_core::{
    CoreView, FineInstance,
    fine::aside::{FineLink, LinkFault, ModelPuts, StaticAnswer, StaticStep, StaticTask, StepAsk},
};
use rustc_hash::FxHashMap;
use std::{
    any::Any,
    collections::VecDeque,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// ASIDE-STALL: a fine job unanswered this long (from when it was asked) is a stall, a fault
/// (the pass's bound; the vines' is the same).
pub use cubarium_gpu::wgpu_backend::render_core::fine::aside::STALL;
const _: () = assert!(STALL.as_millis() == super::lister::STALL.as_millis());
/// ASIDE-STALL: after a fault the fine lists are made on the picture thread this long, then
/// the lister is tried again.
pub const COOL: Duration = Duration::from_secs(5);
/// ASIDE-STALL: the faults after which the fine lists stay on the picture thread.
pub const FAULTS: u32 = 3;

/// FINE-ASIDE: **where the fine models' static list is made**: on the picture thread for
/// each picture (`Sync`, today's, the tools' and captures'), or on the lister (`Aside`, the
/// hosted free camera's). `CUBARIUM_FINE_LISTS=sync|aside` overrides the caller's choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FineLists {
    #[default]
    Sync,
    Aside,
}

impl FineLists {
    /// `CUBARIUM_FINE_LISTS` (`sync` or `aside`) when set, else `asked`.
    pub fn resolve(asked: FineLists) -> FineLists {
        static ENV: std::sync::OnceLock<Option<FineLists>> = std::sync::OnceLock::new();
        let env = *ENV.get_or_init(|| match std::env::var("CUBARIUM_FINE_LISTS").ok().as_deref() {
            Some("sync") => Some(FineLists::Sync),
            Some("aside") => Some(FineLists::Aside),
            Some(other) => {
                eprintln!("cubarium: CUBARIUM_FINE_LISTS={other} is neither sync nor aside; ignored");
                None
            }
            None => None,
        });
        env.unwrap_or(asked)
    }

    pub fn name(self) -> &'static str {
        match self {
            FineLists::Sync => "sync",
            FineLists::Aside => "aside",
        }
    }
}

/// **What a picture's static instances are made from** (the newest asked is used): the
/// feed's plant publication and how the plants step, and the cover bricks' and buildings'
/// instances as the picture made them.
pub(crate) struct StaticInputs {
    /// The feed's plant publication (`None`: no fed plants).
    pub fed: Option<Arc<Vec<PlantSlot>>>,
    pub species: Vec<cubarium_voxel_flora::Species>,
    /// Whether the fine pass draws plants this view, and the first plant slot's model.
    pub plants_on: bool,
    pub first: Option<usize>,
    pub now: f64,
    pub view: CoreView,
    pub size: (u32, u32),
    pub target_px: f32,
    pub per: u16,
    pub world: (f32, f32, bool),
    pub timing: Timing,
    pub exponent: f32,
    pub turn: bool,
    pub candle: Option<crate::voxel::candle::Candle>,
    pub clock_s: f64,
    pub buildings: Vec<FineInstance>,
    pub cover: Vec<FineInstance>,
}

/// **The sink's static step**: the plant tracker (its generation: one made afresh replaces
/// one still out), and the inputs it steps with.
pub(crate) struct StaticSide {
    pub plants: Option<FinePlants>,
    generation: u64,
    inputs: Option<Arc<StaticInputs>>,
    stats: Option<Stats>,
    /// Tests: a step held (until the sender drops or 30 s) or panicking.
    #[cfg(test)]
    trial: Trial,
}

/// Tests: what the lister's next steps do besides their work.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct Trial {
    pub hold: Option<Arc<Mutex<std::sync::mpsc::Receiver<()>>>>,
    pub panic: bool,
    pub started: Option<std::sync::mpsc::Sender<()>>,
}

impl StaticSide {
    fn new(plants: Option<FinePlants>, generation: u64) -> StaticSide {
        StaticSide { plants, generation, inputs: None, stats: None, #[cfg(test)] trial: Trial::default() }
    }
}

impl StaticStep for StaticSide {
    /// Today's picture-thread step ([`VoxelGpuSink::prepare_fine_with_scan`]'s plants) for the
    /// inputs, the plants' puts through `puts`; then the buildings and the cover bricks.
    fn step(&mut self, ask: &StepAsk, puts: &mut ModelPuts<'_>) -> Vec<FineInstance> {
        #[cfg(test)]
        {
            if let Some(s) = &self.trial.started {
                let _ = s.send(());
            }
            if let Some(h) = &self.trial.hold {
                let _ = h.lock().unwrap_or_else(PoisonError::into_inner).recv_timeout(Duration::from_secs(30));
            }
            assert!(!self.trial.panic, "FINE-ASIDE test: a static list fails");
        }
        let Some(inputs) = self.inputs.clone() else { return Vec::new() };
        let mut out = Vec::with_capacity(inputs.buildings.len() + inputs.cover.len());
        if let Some(fp) = self.plants.as_mut() {
            if ask.models_reset {
                fp.reset_uploads();
            }
            if !inputs.plants_on {
                fp.stats.arriving = 0;
            }
            if let (true, Some(first)) = (inputs.plants_on, inputs.first) {
                let list = inputs.fed.as_ref().map(|fed| fp.filter_feed(fed, &inputs.species)).unwrap_or_default();
                fp.set_timing(inputs.timing);
                fp.observe_matched(&list, inputs.now, None);
                let near = super::plant_near_rule(&inputs.view, inputs.size, inputs.target_px, inputs.per, inputs.world);
                let dist2 = super::plant_distance(&inputs.view, inputs.world);
                // No pool: the lister's helpers are never the pose pool (on the sim's CPUs).
                let (selected, _) = super::plant_selection(&list, &near, &fp.fine_lookup(), &dist2, super::PLANT_FINE_ENTRIES, None);
                fp.step_observed(inputs.now, &selected);
                let waiting = fp.waiting_for_room();
                for (slot, model) in fp.puts(false) {
                    if !puts.put(first + slot, model).unwrap_or(false) {
                        fp.put_failed(slot);
                    }
                }
                if !waiting && fp.waiting_for_room() {
                    eprintln!("cubarium: some fine plant models found no room on the device, drawing them coarse until they fit");
                }
                let glow = super::fine_glow(inputs.candle, inputs.clock_s);
                fp.append_instances(&mut out, first, inputs.exponent, inputs.turn, inputs.now, glow);
            }
            self.stats = Some(fp.stats);
        }
        out.extend(inputs.buildings.iter().cloned());
        out.extend(inputs.cover.iter().cloned());
        out
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// A static list asked of the lister, with the step lent to it.
pub(crate) struct FineJob {
    task: StaticTask,
    side: Box<StaticSide>,
}

/// A static list made (or the panic that ended it: the books and the step went with it).
pub(crate) struct FineDone {
    epoch: u64,
    answer: Result<StaticAnswer, String>,
    side: Option<Box<StaticSide>>,
}

impl FineJob {
    /// Run on the lister; a panic answers with its message.
    pub fn run_caught(self) -> FineDone {
        let epoch = self.task.epoch();
        let FineJob { task, mut side } = self;
        match std::panic::catch_unwind(AssertUnwindSafe(move || {
            let answer = task.run(&mut *side);
            (answer, side)
        })) {
            Ok((answer, side)) => FineDone { epoch, answer: Ok(answer), side: Some(side) },
            Err(e) => {
                let why = e.downcast_ref::<&str>().map(|s| s.to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "a panic".into());
                FineDone { epoch, answer: Err(why), side: None }
            }
        }
    }
}

struct Out {
    at: Instant,
}

/// **The link's state**, shared by the sink (which sets the inputs and reads the stats) and
/// the fine pass's link (which posts and receives); locked only for a call, never across a
/// picture, never by the lister.
pub(crate) struct LinkState {
    lister: Option<Lister>,
    /// The step, home (`None`: out with a job, or lost with one).
    side: Option<Box<StaticSide>>,
    plants_gen: u64,
    out: Option<Out>,
    /// The newest inputs a picture asked with.
    inputs: Option<Arc<StaticInputs>>,
    guard: GuardTrack,
    /// The plant publication each recent list was made from (by job id).
    made: VecDeque<(u64, Option<Arc<Vec<PlantSlot>>>)>,
    changed: Option<(usize, usize, Arc<[u32]>)>,
    stats: Option<Stats>,
    /// The step was lost with a job (a panic): the sink makes its plants afresh.
    pub lost: bool,
    pub dropped: u32,
    /// Tests: what the jobs posted from now on do besides their work.
    #[cfg(test)]
    pub trial: Trial,
    /// Tests: told when a picture begins to wait for an answer.
    #[cfg(test)]
    pub waiting: Option<std::sync::mpsc::Sender<()>>,
}

fn lock(m: &Mutex<LinkState>) -> MutexGuard<'_, LinkState> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LinkState {
    pub fn new() -> LinkState {
        LinkState {
            lister: None, side: Some(Box::new(StaticSide::new(None, 0))), plants_gen: 0,
            out: None, inputs: None, guard: GuardTrack::default(), made: VecDeque::new(), changed: None, stats: None, lost: false, dropped: 0,
            #[cfg(test)]
            trial: Trial::default(),
            #[cfg(test)]
            waiting: None,
        }
    }

    /// The plant tracker the step uses from now on (one still out with a job is dropped when
    /// it comes back).
    pub fn set_plants(&mut self, plants: Option<FinePlants>) {
        self.plants_gen += 1;
        self.stats = plants.as_ref().map(|p| p.stats);
        let generation = self.plants_gen;
        match self.side.as_mut() {
            Some(side) => {
                side.plants = plants;
                side.generation = generation;
            }
            None => {
                // The step is out: a fresh one waits home, the one out is dropped on return.
                self.side = Some(Box::new(StaticSide::new(plants, generation)));
            }
        }
        self.lost = false;
    }

    /// The plant tracker taken back (the sink's own path from now on), when home.
    pub fn take_plants(&mut self) -> Option<FinePlants> {
        self.side.as_mut().and_then(|s| s.plants.take())
    }

    pub fn set_inputs(&mut self, inputs: StaticInputs) {
        self.inputs = Some(Arc::new(inputs));
    }

    pub fn stats(&self) -> Option<Stats> {
        self.stats
    }

    /// Whether a job is out (asked and its answer not yet taken).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn job_out(&self) -> bool {
        self.out.is_some()
    }

    /// The lister let go: asked to stop, its thread waited for a moment at most (one held in
    /// a job is left to end on its own; it touches nothing of the sink).
    fn let_go(&mut self) {
        if let Some(mut l) = self.lister.take() {
            l.stop(Duration::from_millis(50));
        }
    }

    fn side_home(&mut self, side: Box<StaticSide>) {
        if side.generation == self.plants_gen && self.side.is_none() {
            self.stats = side.stats.or(self.stats);
            self.side = Some(side);
        }
    }

    fn remember(&mut self, id: u64) {
        let publication = self.inputs.as_ref().and_then(|i| i.fed.clone());
        self.made.retain(|(i, _)| *i != id);
        self.made.push_back((id, publication));
        while self.made.len() > 8 {
            self.made.pop_front();
        }
    }
}

/// The fine pass's link to the sink's lister and step.
pub(crate) struct SinkLink(pub Arc<Mutex<LinkState>>);

impl FineLink for SinkLink {
    fn post(&mut self, task: StaticTask) -> Result<(), StaticTask> {
        let mut st = lock(&self.0);
        if st.out.is_some() {
            return Err(task);
        }
        let Some(mut side) = st.side.take() else { return Err(task) };
        side.inputs = st.inputs.clone();
        #[cfg(test)]
        {
            side.trial = st.trial.clone();
        }
        let lister = match st.lister.clone() {
            Some(l) => l,
            // The fine lists' own thread, spawned here on the picture thread (its CPUs).
            None => match Lister::spawn_fine() {
                Ok(l) => {
                    st.lister = Some(l.clone());
                    l
                }
                Err(e) => {
                    eprintln!("cubarium: the fine lister could not start ({e}); the fine lists are made on the picture thread");
                    st.side = Some(side);
                    return Err(task);
                }
            },
        };
        let (id, at) = (task.id(), task.made_at());
        // One job is out at a time: the place is empty.
        let _ = lister.put_fine(FineJob { task, side });
        st.out = Some(Out { at });
        st.remember(id);
        Ok(())
    }

    fn take_back(&mut self) -> Option<StaticTask> {
        let mut st = lock(&self.0);
        let job = st.lister.as_ref()?.take_fine()?;
        st.out = None;
        st.side_home(job.side);
        Some(job.task)
    }

    fn receive(&mut self, epoch: u64, bound: Duration) -> Result<Option<StaticAnswer>, LinkFault> {
        let mut st = lock(&self.0);
        let deadline = Instant::now() + bound;
        #[cfg(test)]
        if !bound.is_zero()
            && st.out.is_some()
            && let Some(w) = &st.waiting
        {
            let _ = w.send(());
        }
        loop {
            let Some(asked) = st.out.as_ref().map(|o| o.at) else { return Ok(None) };
            let Some(lister) = st.lister.clone() else {
                st.out = None;
                return Err(LinkFault::Gone);
            };
            match lister.fine_done(deadline.saturating_duration_since(Instant::now())) {
                Ok(Some(done)) => {
                    st.out = None;
                    match done.side {
                        Some(side) => st.side_home(side),
                        None => st.lost = true,
                    }
                    if done.epoch != epoch {
                        // An older pass's (or a whole set's) list: never installed.
                        st.dropped += 1;
                        if let Err(why) = done.answer {
                            eprintln!("cubarium: an old fine list panicked ({why})");
                        }
                        continue;
                    }
                    return match done.answer {
                        Ok(answer) => {
                            st.guard.round_trip(answer.made_at().elapsed());
                            Ok(Some(answer))
                        }
                        Err(why) => Err(LinkFault::Panicked(why)),
                    };
                }
                Ok(None) => {
                    if asked.elapsed() >= STALL {
                        return Err(LinkFault::Stalled);
                    }
                    return Ok(None);
                }
                Err(ListerGone) => {
                    st.out = None;
                    return Err(LinkFault::Gone);
                }
            }
        }
    }

    fn out(&self) -> bool {
        lock(&self.0).out.is_some()
    }

    fn step_now(&mut self, ask: &StepAsk, puts: &mut ModelPuts<'_>) -> Option<Vec<FineInstance>> {
        let mut st = lock(&self.0);
        let inputs = st.inputs.clone();
        let side = st.side.as_mut()?;
        side.inputs = inputs;
        #[cfg(test)]
        {
            side.trial = Trial::default();
        }
        let out = side.step(ask, puts);
        st.stats = st.side.as_ref().and_then(|s| s.stats).or(st.stats);
        st.remember(0);
        Some(out)
    }

    fn guard(&mut self, view: &CoreView, size: (u32, u32)) -> (f32, f32) {
        let g = lock(&self.0).guard.observe(view, size, Instant::now());
        (g.travel, g.turn)
    }

    fn changed_stands(&mut self, id: u64) -> Option<Arc<[u32]>> {
        let mut st = lock(&self.0);
        let old = st.made.iter().find(|(i, _)| *i == id)?.1.clone()?;
        let new = st.inputs.as_ref()?.fed.clone()?;
        if Arc::ptr_eq(&old, &new) {
            return None;
        }
        let key = (Arc::as_ptr(&old) as usize, Arc::as_ptr(&new) as usize);
        if let Some((a, b, c)) = &st.changed
            && (*a, *b) == key
        {
            return (!c.is_empty()).then(|| c.clone());
        }
        let changed: Arc<[u32]> = changed_slots(&old, &new).into();
        st.changed = Some((key.0, key.1, changed.clone()));
        (!changed.is_empty()).then_some(changed)
    }
}

/// **The plant numbers that name another stand, or none, in one of two publications**
/// (ascending, each once): what [`StaticLink::changed_stands`] hands the picture. It runs on
/// the picture thread once a world version, over every published plant, so it makes no hash
/// table: the rows the two lists share at their head are passed with one compare each (a
/// publication mostly repeats the last row for row, `FineRows::publish`), and the rest is
/// looked up in a table indexed by plant number, which the feed keeps dense (a number is a
/// slot of its record table). Numbers too sparse for that table take the hashed compare.
/// A number is held by one row of a list; were one held twice in `new`, it counts as changed
/// unless every such row agrees with `old` (the hashed compare took the last row's word).
fn changed_slots(old: &[PlantSlot], new: &[PlantSlot]) -> Vec<u32> {
    let head = old.iter().zip(new).take_while(|(a, b)| a.plant == b.plant && a.stand == b.stand).count();
    let (old, new) = (&old[head..], &new[head..]);
    if old.is_empty() && new.is_empty() {
        return Vec::new();
    }
    let top = old.iter().chain(new).map(|s| s.plant as usize + 1).max().unwrap_or(0);
    let mut changed: Vec<u32> = if top <= 8 * (old.len() + new.len()) + 4096 {
        // The stand each number held in `old`, and whether `new` holds the number at all.
        let mut was: Vec<Option<u64>> = vec![None; top];
        for s in old {
            was[s.plant as usize] = Some(s.stand);
        }
        let mut kept = vec![false; top];
        let mut changed = Vec::new();
        for s in new {
            kept[s.plant as usize] = true;
            if was[s.plant as usize] != Some(s.stand) {
                changed.push(s.plant);
            }
        }
        changed.extend(old.iter().filter(|s| !kept[s.plant as usize]).map(|s| s.plant));
        changed
    } else {
        let stands = |list: &[PlantSlot]| list.iter().map(|s| (s.plant, s.stand)).collect::<FxHashMap<u32, u64>>();
        let (a, b) = (stands(old), stands(new));
        a.iter().filter(|(n, s)| b.get(n) != Some(s)).map(|(n, _)| *n).chain(b.keys().filter(|n| !a.contains_key(n)).copied()).collect()
    };
    changed.sort_unstable();
    changed.dedup();
    changed
}

#[cfg(test)]
mod changed_slots_tests {
    use super::{changed_slots, PlantSlot};
    use std::collections::BTreeMap;

    fn row(plant: u32, stand: u64) -> PlantSlot {
        PlantSlot { stand, species: cubarium_voxel_flora::Species::Bloomcrown, plant, root: [0, 1, 0], top: 1, fine: None }
    }

    /// The law, worked the slow way: every number whose stand is not the same in both lists.
    fn law(old: &[PlantSlot], new: &[PlantSlot]) -> Vec<u32> {
        let map = |l: &[PlantSlot]| l.iter().map(|s| (s.plant, s.stand)).collect::<BTreeMap<u32, u64>>();
        let (a, b) = (map(old), map(new));
        a.keys().chain(b.keys()).copied().collect::<std::collections::BTreeSet<u32>>().into_iter().filter(|n| a.get(n) != b.get(n)).collect()
    }

    /// A small generator with a fixed seed (xorshift), so a failure repeats.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, below: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % below.max(1)
        }
    }

    #[test]
    fn hand_worked_cases() {
        let old = [row(0, 10), row(1, 11), row(2, 12), row(3, 13)];
        assert_eq!(changed_slots(&old, &old), Vec::<u32>::new(), "the same publication");
        assert_eq!(changed_slots(&[], &[]), Vec::<u32>::new());
        assert_eq!(changed_slots(&old, &[]), vec![0, 1, 2, 3], "every plant gone");
        assert_eq!(changed_slots(&[], &old), vec![0, 1, 2, 3], "every plant new");
        // Number 1 now names stand 21, number 3 is gone, number 7 is new, and the order moved.
        let new = [row(2, 12), row(0, 10), row(7, 17), row(1, 21)];
        assert_eq!(changed_slots(&old, &new), vec![1, 3, 7]);
        // A stand that moved to another number changes both numbers.
        assert_eq!(changed_slots(&[row(0, 10), row(1, 11)], &[row(0, 11), row(1, 10)]), vec![0, 1]);
        // Sparse numbers (the hashed compare's side of the switch) answer the same.
        let far = [row(5, 1), row(4_000_000, 2), row(9, 3)];
        let far2 = [row(5, 1), row(4_000_000, 8), row(11, 3)];
        assert_eq!(changed_slots(&far, &far2), vec![9, 11, 4_000_000]);
    }

    #[test]
    fn random_publications_agree_with_the_law() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..400 {
            let n = rng.next(60) as usize;
            let spread = if round % 5 == 0 { 1_000_000 } else { 80 };
            // `old`: `n` rows with distinct numbers, in any order.
            let mut numbers: Vec<u32> = Vec::new();
            while numbers.len() < n {
                let k = rng.next(spread) as u32;
                if !numbers.contains(&k) {
                    numbers.push(k);
                }
            }
            let old: Vec<PlantSlot> = numbers.iter().map(|&k| row(k, 1000 + u64::from(k))).collect();
            // `new`: the same rows, with some dropped, some given another stand, some added, and
            // (every third round) a stretch moved.
            let mut new: Vec<PlantSlot> = old.clone();
            for _ in 0..rng.next(4) {
                if !new.is_empty() {
                    let at = rng.next(new.len() as u64) as usize;
                    match rng.next(3) {
                        0 => { new.remove(at); }
                        1 => new[at].stand += 50_000,
                        _ => {
                            let k = rng.next(spread) as u32;
                            if !new.iter().any(|s| s.plant == k) {
                                new.insert(at, row(k, 7000 + u64::from(k)));
                            }
                        }
                    }
                }
            }
            if round % 3 == 0 && new.len() > 2 {
                let at = rng.next(new.len() as u64) as usize;
                new.rotate_left(at);
            }
            assert_eq!(changed_slots(&old, &new), law(&old, &new), "round {round}: {old:?} -> {new:?}");
            assert_eq!(changed_slots(&new, &old), law(&new, &old), "round {round}, the other way");
        }
    }
}

// --- the sink's side ---------------------------------------------------------------------------

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// FINE-ASIDE: where this sink makes the fine models' static list (`CUBARIUM_FINE_LISTS`
    /// overrides `asked`). A change makes the fine pass afresh on the next picture (its levels
    /// pick again, without fades). ASIDE-STALL: after a fault of the fine lister the lists are
    /// made on the picture thread for [`COOL`], then the lister is tried again (the pass
    /// kept: it takes the link at the next picture); after [`FAULTS`] faults, never again.
    pub fn set_fine_lists(&mut self, asked: FineLists) {
        let want = FineLists::resolve(asked);
        if want == self.fine_lists() {
            return;
        }
        let again = want == FineLists::Aside && self.fine_aside.faults > 0;
        if again && !self.fine_aside.may_try_again(Instant::now()) {
            return;
        }
        match want {
            FineLists::Aside => {
                let mut st = LinkState::new();
                #[cfg(test)]
                {
                    st.trial = self.fine_aside.trial.clone();
                }
                st.set_plants(self.fine_plants.take());
                self.fine_aside.link = Some(Arc::new(Mutex::new(st)));
            }
            FineLists::Sync => self.fine_aside_off(),
        }
        if again {
            self.fine_aside.again += 1;
            self.fine_aside.retry_at = None;
            eprintln!("cubarium: the fine lister is tried again (after {} fault{})", self.fine_aside.faults, if self.fine_aside.faults == 1 { "" } else { "s" });
            return;
        }
        if let Some((core, _)) = self.core.as_mut()
            && core.fine_stats().is_some()
            && let Err(e) = core.set_fine(&self.gpu, &self.renderer, None)
        {
            eprintln!("cubarium: the fine pass could not be dropped for the new fine lists: {e:#}");
        }
    }

    /// Tests: the fine lister's link state.
    #[cfg(test)]
    pub(crate) fn fine_aside_state(&self) -> Option<Arc<Mutex<LinkState>>> {
        self.fine_aside.link.clone()
    }

    /// Where the fine models' static list is made now.
    pub fn fine_lists(&self) -> FineLists {
        if self.fine_aside.link.is_some() { FineLists::Aside } else { FineLists::Sync }
    }

    /// ASIDE-STALL: the fine lister's faults this session and the times it was tried again.
    pub fn fine_aside_faults(&self) -> (u32, u32) {
        (self.fine_aside.faults, self.fine_aside.again)
    }

    /// FINE-ASIDE: the static list made on the picture thread again (the plant tracker taken
    /// home when it is; one out with a job is made afresh with the fine models).
    fn fine_aside_off(&mut self) {
        let Some(state) = self.fine_aside.link.take() else { return };
        if let Some((core, _)) = self.core.as_mut() {
            core.set_fine_link(&self.gpu, None);
        }
        let plants = lock(&state).take_plants();
        if plants.is_some() {
            self.fine_plants = plants;
        } else if self.fine_plant_model.is_some() {
            // Lost or out: the plant tracker made afresh.
            self.fine_plants_afresh();
        }
    }

    /// The plant tracker made afresh (it was lost with a job, or is held by a stalled one):
    /// from the plants' model source the sink keeps, the models kept; without one, the fine
    /// models (and with them the plants) are read again.
    fn fine_plants_afresh(&mut self) {
        match self.fine_plant_source.clone() {
            Some(source) => self.fine_plants = Some(self.new_fine_plants(source)),
            None => self.fine_models = None,
        }
    }

    /// FINE-ASIDE: **the fine lister failed** (it took the static books): the fine pass made
    /// afresh on the picture thread from the next picture, the plant tracker brought home or
    /// made afresh. ASIDE-STALL: the lister is let go (a stalled thread is left to end on its
    /// own) and tried again after [`COOL`]; after [`FAULTS`] faults the lists stay on the
    /// picture thread, said once.
    pub(super) fn fine_aside_given_up(&mut self, why: &str) {
        let s = &mut self.fine_aside;
        s.faults += 1;
        let line = if s.faults >= FAULTS {
            format!("cubarium: the fine lister failed ({why}), {} times now; the fine lists are made on the picture thread for the rest of the session", s.faults)
        } else {
            s.retry_at = Some(Instant::now() + s.cool);
            format!("cubarium: the fine lister failed ({why}); the fine lists are made on the picture thread, the lister tried again in {} s", s.cool.as_secs_f32())
        };
        eprintln!("{line}");
        #[cfg(test)]
        s.said.push(line);
        if let Some(state) = s.link.take() {
            let mut st = lock(&state);
            st.let_go();
            self.fine_plants = st.take_plants();
        }
        if self.fine_plants.is_none() && self.fine_plant_model.is_some() {
            self.fine_plants_afresh();
        }
        if let Some((core, _)) = self.core.as_mut()
            && let Err(e) = core.set_fine(&self.gpu, &self.renderer, None)
        {
            eprintln!("cubarium: the fine pass could not be dropped: {e:#}");
        }
    }

    /// FINE-ASIDE: the link for a fresh fine pass (the fine lists' own lister). CORE-DROP: the
    /// camera's guard starts afresh ([`GuardTrack::restart`]): the pass's first picture makes
    /// its own exact list, and a camera moved while no pass drew (a core dropped and made
    /// again) is not a moving one.
    pub(super) fn fine_link(&mut self) -> Option<Box<dyn FineLink>> {
        let state = self.fine_aside.link.clone()?;
        lock(&state).guard.restart();
        Some(Box::new(SinkLink(state)))
    }

    /// FINE-ASIDE: this picture's static inputs handed to the link (the newest is used).
    pub(super) fn fine_aside_inputs(&mut self, inputs: StaticInputs) {
        if let Some(state) = &self.fine_aside.link {
            lock(state).set_inputs(inputs);
        }
    }

    /// FINE-ASIDE: the plant tracker's stats as of its last step on the lister.
    pub(super) fn fine_aside_plant_stats(&self) -> Option<Stats> {
        self.fine_aside.link.as_ref().and_then(|s| lock(s).stats())
    }

    /// FINE-ASIDE: after a picture's record: a lister that failed (and took the static books)
    /// is given up.
    pub(super) fn fine_aside_check(&mut self) {
        if self.fine_aside.link.is_none() {
            return;
        }
        let failed = self.core.as_ref().and_then(|(core, _)| core.fine_aside_failed());
        let lost = self.fine_aside.link.as_ref().is_some_and(|s| lock(s).lost);
        if let Some(fault) = failed {
            self.fine_aside_given_up(&fault.to_string());
        } else if lost {
            self.fine_aside_given_up("a list panicked");
        }
    }

    /// ASIDE-STALL: **a picture is owed** while the drawn static list is not the exact one
    /// for a still camera: it was drawn late, or made with a guard (the exact list asked at
    /// rest is still to come). The presenter draws on until it is, so a camera that stops
    /// never keeps a late list on screen.
    pub fn fine_aside_owed(&self) -> bool {
        self.fine_aside_meter().is_some_and(|m| m.stale || m.guard != [0.0, 0.0])
    }

    /// FINE-ASIDE: the last picture's static list meter (`None`: on the picture thread).
    pub fn fine_aside_meter(&self) -> Option<cubarium_gpu::wgpu_backend::render_core::fine::aside::AsideMeter> {
        self.core.as_ref().and_then(|(core, _)| core.fine_aside_meter())
    }
}

/// ASIDE-STALL: **the sink's fine lists aside**: the link while they are made on the lister,
/// and the lister's faults (the session's), the times it was tried again, and when it may be
/// tried next.
pub(crate) struct FineAsideState {
    pub link: Option<Arc<Mutex<LinkState>>>,
    pub faults: u32,
    pub again: u32,
    pub retry_at: Option<Instant>,
    /// The cool-down after a fault ([`COOL`]; tests shorten it).
    pub cool: Duration,
    /// Tests: what the jobs of every link made from now on do besides their work.
    #[cfg(test)]
    pub trial: Trial,
    /// Tests: the lines the faults said.
    #[cfg(test)]
    pub said: Vec<String>,
}

impl Default for FineAsideState {
    fn default() -> Self {
        Self {
            link: None, faults: 0, again: 0, retry_at: None, cool: COOL,
            #[cfg(test)]
            trial: Trial::default(),
            #[cfg(test)]
            said: Vec::new(),
        }
    }
}

impl FineAsideState {
    /// Whether the lister may be tried again at `now` (fewer than [`FAULTS`] faults, the
    /// cool-down over).
    fn may_try_again(&self, now: Instant) -> bool {
        self.faults < FAULTS && self.retry_at.is_none_or(|t| now >= t)
    }
}
