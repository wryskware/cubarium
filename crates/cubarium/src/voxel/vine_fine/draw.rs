//! Per-visible-copy LOD and admission. A worker owns each immutable bake input.
//! The render thread only tries channels; it never waits for a bake or a slot.
use super::{
    Cell,
    live::{CLUSTER_BRICKS, OwnerRun, SIDE, Source, StampCache},
};
use cubarium_gpu::{
    fine::{LodLook, LodState, ideal_level},
    wgpu_backend::{
        mesh_core::{haze_reach, in_view, laps_2d},
        render_core::{
            CoreView,
            fine::px_per_voxel,
            vine::{CopyDraw, Faces, Ranges},
        },
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{
    Arc, Mutex, Condvar,
    mpsc::{Receiver, channel},
};

type Key = (Cell, u64, u8);
/// A bake asked for, and the presenter's generation that asked ([`Presenter::forget_device`]).
type Job = (Key, Arc<Source>, u64);
type Answer = (Key, Faces, Vec<OwnerRun>, u64);
const WORLD: u8 = 3;
const JOBS_PER_WORKER: usize = 24;
const UPLOAD_BYTES: usize = 512 * 1024;
const UPLOAD_WRITES: u32 = 64;
type CopyId = (Cell, (i32, i32));

#[derive(Clone, Copy, Default, Debug, serde::Serialize)]
pub struct Counts {
    pub copies_by_level: [u32; 4],
    pub submitted_quads: u64,
    pub resident_bytes: u64,
    pub demoted: u32,
    pub waiting: u32,
    pub workers: usize,
    pub upload_writes: u32,
    pub upload_bytes: usize,
    pub table_bytes: usize,
    pub peak_total_bytes: usize,
    pub peak_total_writes: u32,
    pub peak_upload_writes: u32,
    pub peak_upload_bytes: usize,
    pub fading: u32,
    /// First fully ready frame since detail was enabled; zero while still cold.
    pub first_ready_frame: u64,
    /// PRESENTER-LEAN: vine bricks whose visibility and level this frame tested (0 when the
    /// frame kept the last frame's copies, [`Presenter::keep`]).
    pub scanned: u32,
    /// PIC-VINES: this frame's vine work on the presenter, ms: choosing the copies (the scan
    /// and admission, uploads included) and setting them on the core (draws, rows, table).
    pub select_ms: f32,
    pub set_ms: f32,
    /// PIC-VINES: of the choice, the scan (bricks tested, levels moved, sorted), ms.
    pub scan_ms: f32,
}
#[derive(Default)]
struct Queue {
    pending: std::collections::VecDeque<Job>,
    active: FxHashSet<Key>,
    stopped: bool,
}
struct Worker {
    work: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<Answer>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, bell) = &*self.work;
        lock.lock().unwrap().stopped = true;
        bell.notify_all();
    }
}
impl Worker {
    fn new(threads: usize) -> std::io::Result<Self> {
        let (report, done) = channel();
        let worker = Self { work: Arc::default(), done };
        let cache = Arc::new(StampCache::default());
        for i in 0..threads {
            let cache = cache.clone();
            let work = worker.work.clone();
            let report = report.clone();
            std::thread::Builder::new().name(format!("vine bake {i}")).spawn(move || {
                // APP-PACE: the bakers are made by the presenter; off its reserved CPUs.
                cubarium_session::place_off_presenter();
                let (lock, bell) = &*work;
                loop {
                    let (key, source, generation) = {
                        let queue = lock.lock().unwrap();
                        let mut queue = bell.wait_while(queue, |q| !q.stopped && q.pending.is_empty()).unwrap();
                        if queue.stopped { break; }
                        let job = queue.pending.pop_front().unwrap();
                        queue.active.insert(job.0);
                        job
                    };
                    let (faces, runs) = source.bake_with_owners(key.0, key.2 as usize, Some(&cache));
                    if report.send((key, Arc::new(faces), runs, generation)).is_err() { break; }
                }
            })?;
        }
        Ok(worker)
    }

    fn prioritize(&self, source: &Arc<Source>, requests: &[Key], received: &mut Vec<Key>, generation: u64) {
        let (lock, bell) = &*self.work;
        let Ok(mut queue) = lock.try_lock() else { return };
        for k in received.drain(..) { queue.active.remove(&k); }
        queue.pending.clear();
        for k in requests {
            if !queue.active.contains(k) { queue.pending.push_back((*k, source.clone(), generation)); }
        }
        drop(queue);
        bell.notify_all();
    }
}

#[derive(Default)]
pub struct Presenter {
    worker: Option<Worker>,
    world_id: Option<Arc<()>>,
    threads: usize,
    last: FxHashMap<CopyId, Key>,
    owners: FxHashMap<Key, Vec<OwnerRun>>,
    survivors: FxHashMap<Key, (u64, Option<Ranges>)>,
    received: Vec<Key>,
    /// Keep counts after evicting a level, so a demoted copy never requests it again
    /// merely to rediscover that it cannot fit.
    costs: FxHashMap<Key, usize>,
    ready: FxHashMap<Key, Faces>,
    /// Packed GPU allocations still referenced by a draw or an upload.
    allocated: FxHashSet<Key>,
    book: FxHashMap<(Cell, (i32, i32)), LodState>,
    /// VINE-VRAM: bumped when what was uploaded is gone ([`Self::forget_device`]); bakes
    /// asked before it are discarded when they arrive.
    generation: u64,
    /// VINE-VRAM: forgotten since the last frame: the visible bricks are owed a request, so
    /// the presenter keeps drawing until they are asked for again ([`Self::pending`]).
    forgotten: bool,
    /// PRESENTER-LEAN: what the last chosen frame was chosen for, when it left nothing in
    /// progress ([`Self::keep`]).
    settled: Option<Settled>,
    /// PRESENTER-LEAN: a level state set back by the admission this frame (its next update
    /// may start a fade): the frame is not settled.
    reset: bool,
    pub counts: Counts,
    pub frames: u64,
}

/// PRESENTER-LEAN: the inputs of a frame that left nothing in progress: no bake waited for,
/// no level fading and none set back, nothing forgotten. Asked again with the same inputs,
/// [`Presenter::frame`] would choose the same copies and leave the same state (a fixed point:
/// a settled level state does not move for the same ideal, and every mesh drawn is uploaded
/// whole), so those copies are kept instead ([`Presenter::keep`]).
struct Settled {
    source: Arc<Source>,
    view: CoreView,
    size: (u32, u32),
    look: LodLook,
    limits: (u32, u32),
}

pub(super) fn surviving_ranges(source: &Source, runs: &[OwnerRun]) -> Option<Ranges> {
    let mut ranges = Vec::<std::ops::Range<u32>>::new();
    let mut start = 0;
    let mut missing = false;
    for run in runs {
        if source.survives(run) {
            if let Some(last) = ranges.last_mut().filter(|r| r.end == start) {
                last.end = run.end;
            } else {
                ranges.push(start..run.end);
            }
        } else {
            missing = true;
        }
        start = run.end;
    }
    missing.then(|| Arc::new(ranges))
}

struct Visible {
    brick: Cell,
    rev: u64,
    lap: (i32, i32),
    origin: Cell,
    pixels: f32,
    distance2: f32,
    a: u8,
    b: Option<(u8, f32)>,
}
impl Presenter {
    pub fn with_workers(limit: u32) -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        Self { threads: (limit as usize).clamp(1, 8).min((cpus / 2).max(1)), ..Default::default() }
    }

    pub fn pending(&self) -> bool {
        self.forgotten || self.counts.waiting > 0 || self.counts.fading > 0
    }

    /// PRESENTER-LEAN: **whether this frame keeps the copies the last one chose**, with no scan
    /// of the visible bricks: true when the last frame was settled ([`Settled`]) and this one
    /// asks for the same source (the world version's vines), view, size, level look and caps.
    /// The caller then leaves the core's vine draws as they are; on false it calls
    /// [`Self::frame`]. A kept frame uploads nothing and counts no scanned bricks.
    pub fn keep(&mut self, source: Option<&Arc<Source>>, view: &CoreView, size: (u32, u32), look: LodLook, limits: Option<(u32, u32)>) -> bool {
        let same = match (&self.settled, source, limits) {
            (Some(s), Some(source), Some(limits)) => {
                Arc::ptr_eq(&s.source, source) && s.view == *view && s.size == size && s.look == look && s.limits == limits
            }
            _ => false,
        };
        if same {
            self.frames += 1;
            let c = &mut self.counts;
            c.scanned = 0;
            c.upload_writes = 0;
            c.upload_bytes = 0;
            c.table_bytes = 0;
            (c.select_ms, c.set_ms, c.scan_ms) = (0., 0., 0.);
        }
        same
    }

    /// VINE-VRAM: **the device's vine meshes are gone** (the render core dropped or made anew,
    /// or the vines forgotten after a fault in their allocations): everything this presenter
    /// knew of them is forgotten, as for a fresh build (what is allocated, held or charged,
    /// the baked meshes, the levels and the counts), so no stale mesh is drawn, charged or
    /// awaited. The plain marks show until the visible bricks are baked and uploaded again,
    /// asked for by the next frame. The bake workers keep running; a bake asked before this
    /// is discarded when it arrives.
    pub fn forget_device(&mut self) {
        let worker = self.worker.take();
        // The keys of bakes already answered still leave the workers' in-flight set.
        let received = std::mem::take(&mut self.received);
        *self = Self {
            threads: self.threads,
            worker,
            received,
            generation: self.generation + 1,
            forgotten: true,
            settled: None,
            frames: self.frames,
            ..Default::default()
        };
    }

    pub fn frame(
        &mut self,
        source: Option<&Arc<Source>>,
        view: &CoreView,
        size: (u32, u32),
        look: LodLook,
        now: f64,
        limits: Option<(u32, u32)>,
        upload: impl FnMut(&Faces, usize) -> (bool, usize),
    ) -> Vec<CopyDraw> {
        let (Some(source), Some((qcap, bcap))) = (source, limits) else {
            if self.world_id.is_some() {
                *self = Self { threads: self.threads, ..Default::default() };
            }
            return Vec::new();
        };
        if self.world_id.as_ref().is_some_and(|id| !Arc::ptr_eq(id, &source.world_id)) {
            *self = Self { threads: self.threads, ..Default::default() };
        }
        self.world_id = Some(source.world_id.clone());
        self.forgotten = false;
        self.settled = None;
        self.reset = false;
        let mut moving = false;
        let previous = self.counts;
        self.counts = Counts::default();
        self.frames += 1;
        self.counts.workers = self.threads.max(1);
        if let Some(w) = &self.worker {
            for (k, faces, runs, generation) in w.done.try_iter() {
                self.received.push(k);
                if generation == self.generation && source.bricks.get(&k.0) == Some(&k.1) {
                    self.owners.insert(k, runs);
                    self.costs.insert(k, faces.len());
                    self.ready.insert(k, faces);
                }
            }
        }
        let c = &source.config;
        let dims = [c.width, c.height, c.depth].map(|v| v as f32);
        let laps = laps_2d(view, dims, c.topology.wraps_z(), 0.);
        let scan_at = std::time::Instant::now();
        let mut old = std::mem::take(&mut self.book);
        let mut visible = Vec::new();
        for (lx, lz) in laps.in_view(view, dims, 0.) {
            let at = |p: Cell, step| {
                [
                    p[0] * step + lx * c.width as i32,
                    p[1] * step,
                    p[2] * step + lz * c.depth as i32,
                ]
            };
            let in_picture = |lo: [f32; 3], edge: i32| {
                let hi = lo.map(|v| v + edge as f32);
                lo[1] < view.visible_top(c.height) as f32
                    && in_view(&view.view_proj, lo, hi)
                    && haze_reach(view, lo, hi)
            };
            let edge = SIDE * CLUSTER_BRICKS;
            for (_, bricks) in source
                .clusters
                .iter()
                .filter(|(g, _)| in_picture(at(**g, edge).map(|v| v as f32), edge))
            {
                for &brick in bricks {
                    let rev = source.bricks[&brick];
                    let origin = at(brick, SIDE);
                    let lo = origin.map(|v| v as f32);
                    if !in_picture(lo, SIDE) {
                        continue;
                    }
                    let centre = lo.map(|v| v + SIDE as f32 * 0.5);
                    let pixels = px_per_voxel(view, size, centre);
                    let ideal = ideal_level(pixels, 0.125, look.target_px);
                    let id = (brick, (lx, lz));
                    let mut lod = old.remove(&id).unwrap_or_else(|| LodState::new(ideal, 4));
                    lod.update(ideal, 4, now, &look);
                    self.counts.scanned += 1;
                    moving |= lod.fading(now, &look);
                    let (a, b) = lod.draw(now, &look);
                    self.book.insert(id, lod);
                    if a == WORLD && b.is_none() {
                        self.counts.copies_by_level[3] += 1;
                        continue;
                    }
                    visible.push(Visible {
                        brick,
                        rev,
                        lap: (lx, lz),
                        origin,
                        pixels,
                        distance2: (0..3).map(|i| (centre[i] - view.eye[i]).powi(2)).sum(),
                        a,
                        b,
                    });
                }
            }
        }
        visible
            .sort_unstable_by(|a, b| b.pixels.total_cmp(&a.pixels).then_with(|| a.distance2.total_cmp(&b.distance2)).then(a.origin.cmp(&b.origin)));
        self.counts.scan_ms = scan_at.elapsed().as_secs_f32() * 1e3;
        let draws = self.admit(source, visible, u64::from(qcap), u64::from(bcap), upload);
        self.counts.peak_upload_bytes = previous.peak_upload_bytes.max(self.counts.upload_bytes);
        self.counts.peak_upload_writes = previous.peak_upload_writes.max(self.counts.upload_writes);
        self.counts.peak_total_writes = previous.peak_total_writes;
        self.counts.peak_total_bytes = previous.peak_total_bytes;
        let first_ready = previous.first_ready_frame;
        self.counts.first_ready_frame = if first_ready == 0 && !self.pending() {
            self.frames
        } else {
            first_ready
        };
        if !self.pending() && !moving && !self.reset {
            self.settled = Some(Settled { source: source.clone(), view: *view, size, look, limits: (qcap, bcap) });
        }
        draws
    }

    fn admit(
        &mut self,
        source: &Arc<Source>,
        visible: Vec<Visible>,
        qcap: u64,
        bcap: u64,
        mut upload: impl FnMut(&Faces, usize) -> (bool, usize),
    ) -> Vec<CopyDraw> {
        let mut draws = Vec::new();
        let mut kept = FxHashSet::default();
        let mut retained = FxHashSet::default();
        let mut seen = FxHashSet::default();
        let mut drawn = FxHashSet::default();
        let window = self.threads.max(1) * JOBS_PER_WORKER;
        let mut requests = Vec::with_capacity(window);
        let mut requested = FxHashSet::default();
        let previous = std::mem::take(&mut self.last);
        let mut quads = 0;
        let mut bytes = 0;
        'copies: for v in visible {
            let id = (v.brick, v.lap);
            let key = |l| (v.brick, v.rev, l);
            let cost = |k: &Key| self.costs.get(k).copied().unwrap_or(0) as u64;
            let membership = source.membership.get(&v.brick).copied().unwrap_or(0);
            let held = previous.get(&id).copied().and_then(|k| {
                let faces = self.ready.get(&k)?;
                let ranges = if k.1 < membership {
                    let entry = self.survivors.entry(k).or_insert((k.1, None));
                    if entry.0 != membership {
                        *entry = (membership, self.owners.get(&k).and_then(|runs| surviving_ranges(source, runs)));
                    }
                    entry.1.clone()
                } else {
                    None
                };
                let n = ranges.as_ref().map_or(faces.len() as u64,
                    |runs| runs.iter().map(|r| u64::from(r.end - r.start)).sum());
                let extra = if kept.contains(&k) { 0 } else { cost(&k) * 8 };
                (n > 0 && quads + n <= qcap && bytes + extra <= bcap).then_some((k, ranges, n, extra))
            });
            let mut a = v.a;
            let mut b = v.b;
            let mut available = None;
            loop {
                let layers = [Some(a), b.map(|p| p.0)].map(|l| l.filter(|&n| n < WORLD).map(key));
                let keys = || layers.iter().flatten().copied();
                seen.extend(keys());
                if keys().next().is_none() {
                    break;
                }
                let q = keys().map(|k| cost(&k)).sum::<u64>();
                let mem = keys().filter(|k| !kept.contains(k)).map(|k| cost(&k) * 8).sum::<u64>();
                // An incomplete replacement and the held mesh may both need space.
                let reserve = held.as_ref().map_or(0, |(k, _, _, extra)|
                    if keys().any(|next| next == *k) { 0 } else { *extra });
                if qcap == 0 || bcap == 0 || quads + q > qcap || bytes + mem + reserve > bcap {
                    if a == v.a && b == v.b { self.counts.demoted += 1; }
                    a = b.map_or_else(|| (a + 1).min(WORLD), |p| a.max(p.0));
                    b = None;
                    continue;
                }
                let mut complete = true;
                for k in keys() {
                    if let Some(faces) = self.ready.get(&k) {
                        retained.insert(k);
                        if !drawn.contains(&k) {
                            let budget = if self.counts.upload_writes < UPLOAD_WRITES {
                                UPLOAD_BYTES - self.counts.upload_bytes
                            } else { 0 };
                            let (done, sent) = upload(faces, budget);
                            self.counts.upload_bytes += sent;
                            self.counts.upload_writes += u32::from(sent != 0);
                            if done { drawn.insert(k); } else { complete = false; }
                            if (done || sent > 0 || self.allocated.contains(&k)) && kept.insert(k) {
                                bytes += faces.len() as u64 * 8;
                            }
                        }
                    } else {
                        complete = false;
                        if requests.len() < window && requested.insert(k) { requests.push(k); }
                    }
                }
                if !complete {
                    self.counts.waiting += 1;
                    available = keys().find(|k| drawn.contains(k)).map(|k| (k, None, cost(&k)));
                    break;
                }
                quads += q;
                self.counts.copies_by_level[a as usize] += 1;
                if let Some((other, _)) = b {
                    self.counts.copies_by_level[other as usize] += 1;
                    self.counts.fading += 1;
                }
                let weight_b = b.map_or(0., |p| p.1);
                if let Some(k) = layers[usize::from(weight_b >= 0.5)].or(layers[0]).or(layers[1]) {
                    self.last.insert(id, k);
                }
                draws.push(CopyDraw { origin: v.origin, lap: v.lap, ranges: None,
                    layers: layers.map(|k| k.map(|k| self.ready[&k].clone())), weight_b });
                continue 'copies;
            }
            // A rejected, unfinished or superseded request can fall back to the
            // last complete mesh, even when all candidate levels exceeded a cap.
            let fallback = held.filter(|(k, _, _, _)|
                drawn.contains(k) || upload(&self.ready[k], 0).0)
                .map(|(k, ranges, n, _)| (k, ranges, n))
                .or(available);
            if let Some((k, ranges, n)) = fallback {
                quads += n;
                if kept.insert(k) { bytes += cost(&k) * 8; }
                drawn.insert(k);
                retained.insert(k);
                seen.insert(k);
                self.last.insert(id, k);
                self.counts.copies_by_level[k.2 as usize] += 1;
                draws.push(CopyDraw { origin: v.origin, lap: v.lap, ranges,
                    layers: [Some(self.ready[&k].clone()), None], weight_b: 0. });
                self.book.insert(id, LodState::new(f32::from(k.2), 4));
                self.reset = true;
            } else {
                if b.is_some() {
                    self.book.insert(id, LodState::new(f32::from(WORLD), 4));
                    self.reset = true;
                }
                self.counts.copies_by_level[3] += 1;
            }
        }
        if self.worker.is_none() && !requests.is_empty() {
            self.worker = Worker::new(self.threads.max(1)).ok();
        }
        if let Some(worker) = &self.worker {
            worker.prioritize(source, &requests, &mut self.received, self.generation);
        }
        self.owners.retain(|k, _| retained.contains(k));
        self.survivors.retain(|k, _| retained.contains(k));
        self.ready.retain(|k, _| retained.contains(k));
        self.costs.retain(|k, _| seen.contains(k));
        self.allocated = kept;
        self.counts.submitted_quads = quads;
        self.counts.resident_bytes = bytes;
        draws
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::vine_fine::live::empty_source;
    use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
    use cubarium_voxel::{Config, Topology};

    fn copy(lap: i32, fade: Option<(u8, f32)>) -> Visible {
        Visible {
            brick: [0; 3],
            rev: 1,
            lap: (0, lap),
            origin: [0, 0, 32 * lap],
            pixels: 1.,
            distance2: 1.,
            a: 0,
            b: fade,
        }
    }

    #[test]
    fn unbuilt_stays_plain_and_both_fade_layers_and_laps_pay_their_cost() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let key = |level| ([0; 3], 1, level);
        assert!(p.admit(&source, vec![copy(0, None)], 20, 160, |_, _| (true, 0)).is_empty());
        assert_eq!(p.counts.waiting, 1);
        let fill = |p: &mut Presenter| {
            for (l, n) in [(0, 4), (1, 2), (2, 1)] {
                p.ready.insert(key(l), Arc::new(vec![[0; 2]; n]));
                p.costs.insert(key(l), n);
            }
        };
        fill(&mut p);
        let fade = Some((1, 0.5));
        let draws = p.admit(&source, vec![copy(0, fade), copy(1, None)], 10, 48, |_, _| (true, 0));
        assert_eq!(draws.len(), 2);
        assert!(Arc::ptr_eq(
            draws[0].layers[0].as_ref().unwrap(),
            draws[1].layers[0].as_ref().unwrap()
        ));
        assert_eq!(
            (p.counts.submitted_quads, p.counts.resident_bytes),
            (10, 48)
        );
        // Six faces exceed either limit. The coarser half alone fits.
        for (q, b) in [(5, 48), (6, 40)] {
            fill(&mut p);
            let draws = p.admit(&source, vec![copy(0, fade)], q, b, |_, _| (true, 0));
            assert_eq!(draws.len(), 1);
            assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 2);
            assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (2, 16));
            assert_eq!(p.ready.len(), 1);
        }
    }

    #[test]
    fn an_unbuilt_level_does_not_hide_the_current_mesh_during_a_fade() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let outgoing = ([0; 3], 1, 0);
        p.ready.insert(outgoing, Arc::new(vec![[0; 2]; 4]));
        p.costs.insert(outgoing, 4);
        let draws = p.admit(&source, vec![copy(0, Some((1, 0.5)))], 4, 32, |_, _| (true, 0));
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 4);
        assert!(draws[0].layers[1].is_none());
        assert_eq!(p.counts.waiting, 1);
        assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (4, 32));
        assert_eq!(p.book[&([0; 3], (0, 0))].level(), 0);
    }

    #[test]
    fn changing_bricks_keep_their_last_draw_through_growth_rock_edits_and_partial_uploads() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let old = Arc::new(vec![[10, 0]; 4]);
        let new = Arc::new(vec![[20, 0]; 5]);
        let key = |rev| ([0; 3], rev, 0);
        p.ready.insert(key(1), old.clone());
        p.costs.insert(key(1), 4);
        p.admit(&source, vec![copy(0,None)], 10, 80, |_,_| (true,0));
        let next = |rev| Visible { rev, ..copy(0,None) };
        for rev in [2,3] {
            let draw = p.admit(&source, vec![next(rev)], 10, 80, |_,_| (true,0));
            assert!(Arc::ptr_eq(&old, draw[0].layers[0].as_ref().unwrap()));
            assert_eq!(p.counts.resident_bytes, 32);
        }
        p.ready.insert(key(3), new.clone());
        p.costs.insert(key(3), 5);
        let held = p.admit(&source, vec![next(3)], 10, 80, |f,_|
            if Arc::ptr_eq(f, &old) { (true,0) } else { (false,8) });
        assert!(Arc::ptr_eq(&old, held[0].layers[0].as_ref().unwrap()));
        assert_eq!(p.counts.resident_bytes, (4 + 5) * 8);
        let swap = p.admit(&source, vec![next(3)], 10, 80, |_,_| (true,32));
        assert!(Arc::ptr_eq(&new, swap[0].layers[0].as_ref().unwrap()));
        assert_eq!(p.counts.resident_bytes, 40);
        assert!(p.admit(&source, vec![], 10, 80, |_,_| (true,0)).is_empty());
        assert!(p.ready.is_empty() && p.last.is_empty());
    }

    #[test]
    fn camera_jump_replaces_waiting_requests_in_visible_priority_order() {
        let source = Arc::new(empty_source(Config::default()));
        let worker = Worker { work: Arc::default(), done: channel().1 };
        let key = |x| ([x,0,0], 1, 0);
        worker.prioritize(&source, &[key(0), key(1), key(2)], &mut Vec::new(), 0);
        {
            let mut q = worker.work.0.lock().unwrap();
            let job = q.pending.pop_front().unwrap();
            q.active.insert(job.0);
        }
        worker.prioritize(&source, &[key(9), key(0), key(8)], &mut Vec::new(), 0);
        assert_eq!(worker.work.0.lock().unwrap().pending.iter().map(|j| j.0).collect::<Vec<_>>(),
            [key(9), key(8)]);
    }

    #[test]
    fn a_large_result_spans_upload_frames_without_exposing_an_incomplete_mesh() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let key = ([0;3],1,0);
        let bytes = UPLOAD_BYTES + 8;
        p.ready.insert(key, Arc::new(vec![[0;2]; bytes/8]));
        p.costs.insert(key, bytes/8);
        let mut offset = 0;
        let mut upload = |_: &Faces, budget| {
            let sent = (bytes-offset).min(budget);
            offset += sent;
            (offset == bytes, sent)
        };
        let first = p.admit(&source, vec![copy(0,None)], bytes as u64, bytes as u64, &mut upload);
        assert!(first.is_empty());
        assert_eq!(p.counts.upload_bytes, UPLOAD_BYTES);
        assert_eq!(p.counts.waiting, 1);
        p.counts = Counts::default();
        let second = p.admit(&source, vec![copy(0,None)], bytes as u64, bytes as u64, &mut upload);
        assert_eq!(second.len(), 1);
        assert_eq!(p.counts.upload_bytes, 8);
        assert_eq!(p.counts.waiting, 0);
    }

    #[test]
    fn near_and_far_copies_of_one_brick_take_different_levels() {
        let c = Config {
            width: 32,
            height: 16,
            depth: 32,
            topology: Topology::Torus,
            ..Default::default()
        };
        let mut source = empty_source(c);
        source.set_brick([0; 3], Some(1));
        let mut p = Presenter::default();
        for l in 0..3 {
            let k = ([0; 3], 1, l);
            p.ready.insert(k, Arc::new(vec![[l as u32, 0]]));
            p.costs.insert(k, 1);
        }
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook {
            target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125,
            ..Default::default()
        };
        let draws = p.frame(
            Some(&Arc::new(source)),
            &view,
            size,
            look,
            0.,
            Some((1000, 1000)), |_, _| (true, 0),
        );
        let level = |lap| {
            draws.iter().find(|d| d.lap == (0, lap)).unwrap().layers[0]
                .as_ref()
                .unwrap()[0][0]
        };
        assert!(level(0) < level(1));
    }

    #[test]
    fn refused_level_upload_keeps_the_resident_revision() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let next = Arc::new(vec![[1 << 21, 0]]);
        let old_key = ([0; 3], 1, 0);
        let next_key = ([0; 3], 2, 1);
        presenter.costs.insert(old_key, 1);
        presenter.ready.insert(old_key, old.clone());
        let first = presenter.admit(&source, vec![copy(0, None)], 1, 8, |_, _| (true, 8));
        assert_eq!(first.len(), 1);

        // A new revision and level arrive together. Either quad fits alone.
        // The allocator still holds the old eight bytes and declines to stage
        // the replacement this frame. The old mesh remains complete and fits.
        presenter.costs.insert(next_key, 1);
        presenter.ready.insert(next_key, next);
        presenter.counts = Counts::default();
        let changed = Visible { rev: 2, a: 1, ..copy(0, None) };
        let draws = presenter.admit(&source, vec![changed], 1, 8,
            |faces, _| (Arc::ptr_eq(faces, &old), 0));
        assert_eq!(draws.len(), 1, "a refused allocation hid the complete mesh");
        assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
        assert!(draws[0].layers[1].is_none());
    }

    #[test]
    fn vine_replacement_over_the_quad_cap_keeps_the_resident_mesh() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let key = ([0; 3], 1, 0);
        presenter.costs.insert(key, old.len());
        presenter.ready.insert(key, old.clone());
        let first = presenter.admit(&source, vec![copy(0, None)], 1, 64, |_, _| (true, 8));
        assert_eq!(first.len(), 1);

        for level in 0..3 {
            let key = ([0; 3], 2, level);
            presenter.costs.insert(key, 2);
            presenter.ready.insert(key, Arc::new(vec![[0, 0]; 2]));
        }
        presenter.counts = Counts::default();
        let changed = Visible { rev: 2, ..copy(0, None) };
        let draws = presenter.admit(&source, vec![changed], 1, 64, |faces, bytes| {
            assert!(Arc::ptr_eq(faces, &old), "over-cap geometry began uploading");
            assert_eq!(bytes, 0);
            (true, 0)
        });
        assert_eq!(draws.len(), 1);
        assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
        assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (1, 8));
    }

    #[test]
    fn superseding_a_staged_vine_level_releases_its_bytes_after_the_frame() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let staged = Arc::new(vec![[1, 0]; 2]);
        let replacement = Arc::new(vec![[2, 0]; 2]);
        let put = |presenter: &mut Presenter, rev, level, faces: &Faces| {
            let key = ([0; 3], rev, level);
            presenter.costs.insert(key, faces.len());
            presenter.ready.insert(key, faces.clone());
        };
        put(&mut presenter, 1, 0, &old);
        presenter.admit(&source, vec![copy(0, None)], 3, 24, |_, _| (true, 8));
        put(&mut presenter, 2, 1, &staged);

        for sent in [8, 0] {
            presenter.counts = Counts::default();
            let changed = Visible { rev: 2, a: 1, ..copy(0, None) };
            let draws = presenter.admit(&source, vec![changed], 3, 24, |faces, _| {
                if Arc::ptr_eq(faces, &old) { (true, 0) } else { (false, sent) }
            });
            assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
            assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (1, 24));
        }

        put(&mut presenter, 2, 2, &replacement);
        for (complete, expected, quads, bytes) in [(false, &old, 1, 8), (true, &replacement, 2, 16)] {
            presenter.counts = Counts::default();
            let changed = Visible { rev: 2, a: 2, ..copy(0, None) };
            let draws = presenter.admit(&source, vec![changed], 3, 24, |faces, _| {
                if Arc::ptr_eq(faces, &old) { (true, 0) } else {
                    assert!(Arc::ptr_eq(faces, &replacement));
                    (complete, if complete { 16 } else { 0 })
                }
            });
            assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), expected));
            assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (quads, bytes));
        }
        assert!(presenter.admit(&source, Vec::new(), 3, 24, |_, _| unreachable!()).is_empty());
        assert_eq!(presenter.counts.resident_bytes, 0);
        assert!(presenter.allocated.is_empty());
    }

    /// VINE-VRAM: the device's vine meshes gone (a core dropped by the fit, or the vines
    /// forgotten after a fault): the presenter starts afresh with the same bake workers. A bake
    /// asked before arrives afterwards and is never drawn; its key leaves the workers' in-flight
    /// set, so the brick is asked for again under the new generation and drawn once that bake
    /// arrives. Rejects a presenter that drops its workers, that draws a stale bake, or that
    /// never asks again for a brick whose bake was in flight.
    #[test]
    fn forgetting_the_device_keeps_the_workers_and_discards_earlier_bakes() {
        let c = Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() };
        let mut source = empty_source(c);
        source.set_brick([0; 3], Some(1));
        let source = Arc::new(source);
        let (report, done) = channel();
        let mut p = Presenter { threads: 1, ..Default::default() };
        p.worker = Some(Worker { work: Arc::default(), done });
        let work = p.worker.as_ref().unwrap().work.clone();
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125, ..Default::default() };
        let frame = |p: &mut Presenter| p.frame(Some(&source), &view, size, look, 0., Some((1000, 1000)), |_, _| (true, 0));
        assert!(frame(&mut p).is_empty(), "nothing baked yet: plain marks");
        // A worker takes the first bake asked (generation 0) ...
        let (key, _, asked_in) = {
            let mut q = work.0.lock().unwrap();
            let job = q.pending.pop_front().expect("a bake asked for");
            q.active.insert(job.0);
            job
        };
        assert_eq!(asked_in, 0);
        p.forget_device();
        assert!(p.worker.as_ref().is_some_and(|w| Arc::ptr_eq(&w.work, &work)), "the same bake workers");
        assert!(p.pending(), "a forgotten presenter owes the next frame its requests");
        // ... and answers after the forget.
        let faces = || Arc::new(vec![[0u32; 2]; 3]);
        report.send((key, faces(), Vec::new(), asked_in)).unwrap();
        assert!(frame(&mut p).is_empty(), "a bake asked before the forget is drawn");
        assert!(p.ready.is_empty(), "a bake asked before the forget is kept");
        {
            let q = work.0.lock().unwrap();
            assert!(!q.active.contains(&key), "the discarded bake's key stays in flight");
            assert!(q.pending.iter().any(|j| j.0 == key && j.2 == 1), "the brick is not asked for again under the new generation");
        }
        report.send((key, faces(), Vec::new(), 1)).unwrap();
        assert!(!frame(&mut p).is_empty(), "the bake asked again is drawn");
    }

    /// PRESENTER-LEAN: a settled choice asked again with the same inputs keeps its copies and
    /// scans nothing; a moved camera, another world version (a new source), a frame still
    /// waiting for a bake, or a fade in progress choose again.
    #[test]
    fn a_still_settled_frame_keeps_its_copies_and_a_change_scans_again() {
        let c = Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() };
        let built = |rev| {
            let mut s = empty_source(c.clone());
            s.set_brick([0; 3], Some(rev));
            Arc::new(s)
        };
        let source = built(1);
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125, ..Default::default() };
        let mut p = Presenter::default();
        for l in 0..3 {
            p.ready.insert(([0; 3], 1, l), Arc::new(vec![[l as u32, 0]]));
            p.costs.insert(([0; 3], 1, l), 1);
        }
        let limits = Some((1000, 1000));
        let drawn = p.frame(Some(&source), &view, size, look, 0., limits, |_, _| (true, 0));
        assert!(!drawn.is_empty() && !p.pending());
        assert!(p.counts.scanned > 0, "the first frame tests the visible bricks");
        // The same inputs a moment later: kept, nothing scanned.
        assert!(p.keep(Some(&source), &view, size, look, limits));
        assert_eq!(p.counts.scanned, 0);
        // A camera move, another world version or other caps: chosen again.
        let moved = CoreCamera::perspective([4., 4., 4.], 10., 5., 45., 12.).view(size);
        assert!(!p.keep(Some(&source), &moved, size, look, limits));
        assert!(!p.keep(Some(&built(1)), &view, size, look, limits), "a new source is a new world version");
        assert!(!p.keep(Some(&source), &view, size, look, Some((999, 1000))));
        assert!(!p.keep(None, &view, size, look, limits));
        // A frame drawn from the moved camera is settled for that camera only.
        p.frame(Some(&source), &moved, size, look, 1., limits, |_, _| (true, 0));
        assert!(p.keep(Some(&source), &moved, size, look, limits));
        assert!(!p.keep(Some(&source), &view, size, look, limits));
        // Waiting for a bake (nothing ready for the new revision): never settled.
        let next = built(2);
        let mut q = Presenter::default();
        q.frame(Some(&next), &view, size, look, 0., limits, |_, _| (true, 0));
        assert!(q.pending() && !q.keep(Some(&next), &view, size, look, limits));
        // A level change fading (a coarser aim moves the near brick two levels): never settled
        // until its fade ends.
        let coarse = LodLook { target_px: look.target_px * 4., ..look };
        p.frame(Some(&source), &view, size, look, 2., limits, |_, _| (true, 0));
        p.frame(Some(&source), &view, size, coarse, 2.01, limits, |_, _| (true, 0));
        assert!(p.counts.fading > 0, "the coarser aim changes the brick's level");
        assert!(!p.keep(Some(&source), &view, size, coarse, limits), "a fade in progress is drawn every frame");
        p.frame(Some(&source), &view, size, coarse, 2.01 + f64::from(look.fade_s) + 0.01, limits, |_, _| (true, 0));
        assert!(p.keep(Some(&source), &view, size, coarse, limits), "settled once the fade is over");
    }
}
