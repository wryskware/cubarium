//! Per-visible-copy LOD and admission. A worker owns each immutable bake input.
//! The render thread only tries channels; it never waits for a bake or a slot.
use super::{
    Cell,
    live::{CLUSTER_BRICKS, SIDE, Source},
};
use cubarium_gpu::{
    fine::{LodLook, LodState, ideal_level},
    wgpu_backend::{
        mesh_core::{haze_reach, in_view, laps_2d},
        render_core::{
            CoreView,
            fine::px_per_voxel,
            vine::{CopyDraw, Faces},
        },
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{
    Arc,
    mpsc::{Receiver, SyncSender, channel, sync_channel},
};

type Key = (Cell, u64, u8);
type Job = (Key, Arc<Source>);
type Answer = (Key, Faces);
const WORLD: u8 = 3;
const QUEUED: usize = 8;

#[derive(Clone, Copy, Default, Debug, serde::Serialize)]
pub struct Counts {
    pub copies_by_level: [u32; 4],
    pub submitted_quads: u64,
    pub resident_bytes: u64,
    pub demoted: u32,
    pub waiting: u32,
    pub fading: u32,
    /// First fully ready frame since detail was enabled; zero while still cold.
    pub first_ready_frame: u64,
}
struct Worker {
    jobs: SyncSender<Job>,
    done: Receiver<Answer>,
}
impl Worker {
    fn new() -> std::io::Result<Self> {
        let (jobs, work) = sync_channel::<Job>(QUEUED);
        let (report, done) = channel();
        std::thread::Builder::new()
            .name("vine brick bake".into())
            .spawn(move || {
                while let Ok((key, source)) = work.recv() {
                    let faces = Arc::new(source.bake(key.0, key.2 as usize));
                    if report.send((key, faces)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { jobs, done })
    }
}

#[derive(Default)]
pub struct Presenter {
    worker: Option<Worker>,
    queued: FxHashSet<Key>,
    /// Keep counts after evicting a level, so a demoted copy never requests it again
    /// merely to rediscover that it cannot fit.
    costs: FxHashMap<Key, usize>,
    ready: FxHashMap<Key, Faces>,
    book: FxHashMap<(Cell, (i32, i32)), LodState>,
    pub counts: Counts,
    pub frames: u64,
}

struct Visible {
    brick: Cell,
    rev: u64,
    lap: (i32, i32),
    origin: Cell,
    pixels: f32,
    a: u8,
    b: Option<(u8, f32)>,
}
impl Presenter {
    pub fn pending(&self) -> bool {
        self.counts.waiting > 0 || self.counts.fading > 0
    }

    pub fn frame(
        &mut self,
        source: Option<&Arc<Source>>,
        view: &CoreView,
        size: (u32, u32),
        look: LodLook,
        now: f64,
        limits: Option<(u32, u32)>,
    ) -> Vec<CopyDraw> {
        let first_ready = self.counts.first_ready_frame;
        self.counts = Counts::default();
        let (Some(source), Some((qcap, bcap))) = (source, limits) else {
            self.ready.clear();
            self.book.clear();
            self.costs.clear();
            self.frames = 0;
            if let Some(worker) = &self.worker {
                for (k, _) in worker.done.try_iter() {
                    self.queued.remove(&k);
                }
            }
            return Vec::new();
        };
        self.frames += 1;
        if let Some(w) = &self.worker {
            for (k, faces) in w.done.try_iter() {
                self.queued.remove(&k);
                if source.bricks.get(&k.0) == Some(&k.1) {
                    self.costs.insert(k, faces.len());
                    self.ready.insert(k, faces);
                }
            }
        }
        let c = &source.config;
        let dims = [c.width, c.height, c.depth].map(|v| v as f32);
        let laps = laps_2d(view, dims, c.topology.wraps_z(), 0.);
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
                        a,
                        b,
                    });
                }
            }
        }
        visible
            .sort_unstable_by(|a, b| b.pixels.total_cmp(&a.pixels).then(a.origin.cmp(&b.origin)));
        let draws = self.admit(source, visible, u64::from(qcap), u64::from(bcap));
        self.counts.first_ready_frame = if first_ready == 0 && !self.pending() {
            self.frames
        } else {
            first_ready
        };
        draws
    }

    fn admit(
        &mut self,
        source: &Arc<Source>,
        visible: Vec<Visible>,
        qcap: u64,
        bcap: u64,
    ) -> Vec<CopyDraw> {
        let mut draws = Vec::new();
        let mut kept = FxHashSet::default();
        let mut seen = FxHashSet::default();
        let mut quads = 0;
        let mut bytes = 0;
        for v in visible {
            let key = |l| (v.brick, v.rev, l);
            let mut a = v.a;
            let mut b = v.b;
            loop {
                let keys: Vec<_> = [Some(a), b.map(|p| p.0)]
                    .into_iter()
                    .flatten()
                    .filter(|&l| l < WORLD)
                    .map(key)
                    .collect();
                if keys.is_empty() {
                    self.counts.copies_by_level[3] += 1;
                    break;
                }
                seen.extend(keys.iter().copied());
                let mut q = 0;
                let mut mem = 0;
                for k in &keys {
                    let count = self.costs.get(k).copied().unwrap_or(0) as u64;
                    q += count;
                    if !kept.contains(k) {
                        mem += count * 8;
                    }
                }
                if qcap == 0 || bcap == 0 || quads + q > qcap || bytes + mem > bcap {
                    if a == v.a && b == v.b {
                        self.counts.demoted += 1;
                    }
                    a = b.map_or_else(|| (a + 1).min(WORLD), |p| a.max(p.0));
                    b = None;
                    continue;
                }
                let missing = keys
                    .iter()
                    .filter(|k| !self.ready.contains_key(k))
                    .copied()
                    .collect::<Vec<_>>();
                if !missing.is_empty() {
                    for k in missing {
                        if self.queued.len() < QUEUED && !self.queued.contains(&k) {
                            if self.worker.is_none() {
                                self.worker = Worker::new().ok();
                            }
                            if self
                                .worker
                                .as_ref()
                                .is_some_and(|w| w.jobs.try_send((k, source.clone())).is_ok())
                            {
                                self.queued.insert(k);
                            }
                        }
                    }
                    self.counts.waiting += 1;
                    if let Some((next, _)) = b {
                        // Hold the current level until both sides can draw. Restart the
                        // transition on the first frame with its destination resident.
                        let available = if a == WORLD || self.ready.contains_key(&key(a)) {
                            a
                        } else if self.ready.contains_key(&key(next)) {
                            next
                        } else {
                            WORLD
                        };
                        self.book.insert((v.brick, v.lap), LodState::new(f32::from(available), 4));
                        a = available;
                        b = None;
                        continue;
                    }
                    self.counts.copies_by_level[3] += 1;
                    break;
                }
                quads += q;
                bytes += mem;
                kept.extend(keys);
                self.counts.copies_by_level[a as usize] += 1;
                if let Some((other, _)) = b {
                    self.counts.copies_by_level[other as usize] += 1;
                    self.counts.fading += 1;
                }
                draws.push(CopyDraw {
                    origin: v.origin,
                    lap: v.lap,
                    layers: [
                        self.ready.get(&key(a)).cloned(),
                        b.and_then(|p| self.ready.get(&key(p.0)).cloned()),
                    ],
                    weight_b: b.map_or(0., |p| p.1),
                });
                break;
            }
        }
        self.ready.retain(|k, _| kept.contains(k));
        self.costs.retain(|k, _| seen.contains(k));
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
            a: 0,
            b: fade,
        }
    }

    #[test]
    fn unbuilt_stays_plain_and_both_fade_layers_and_laps_pay_their_cost() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let key = |level| ([0; 3], 1, level);
        p.queued.insert(key(0));
        assert!(p.admit(&source, vec![copy(0, None)], 20, 160).is_empty());
        assert_eq!(p.counts.waiting, 1);
        let fill = |p: &mut Presenter| {
            for (l, n) in [(0, 4), (1, 2), (2, 1)] {
                p.ready.insert(key(l), Arc::new(vec![[0; 2]; n]));
                p.costs.insert(key(l), n);
            }
        };
        fill(&mut p);
        let fade = Some((1, 0.5));
        let draws = p.admit(&source, vec![copy(0, fade), copy(1, None)], 10, 48);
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
            let draws = p.admit(&source, vec![copy(0, fade)], q, b);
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
        let arriving = ([0; 3], 1, 1);
        p.queued.insert(arriving);
        p.ready.insert(outgoing, Arc::new(vec![[0; 2]; 4]));
        p.costs.insert(outgoing, 4);
        let draws = p.admit(&source, vec![copy(0, Some((1, 0.5)))], 4, 32);
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 4);
        assert!(draws[0].layers[1].is_none());
        assert_eq!(p.counts.waiting, 1);
        assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (4, 32));
        assert_eq!(p.book[&([0; 3], (0, 0))].level(), 0);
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
            Some((1000, 1000)),
        );
        let level = |lap| {
            draws.iter().find(|d| d.lap == (0, lap)).unwrap().layers[0]
                .as_ref()
                .unwrap()[0][0]
        };
        assert!(level(0) < level(1));
    }
}
