//! **RB-UNTANGLE: the pack prepares, the presenter adopts** (render rebuild step 1; Astra's
//! design part 3, `design/7_Research/astra-render-rethink-2026-10-31.md`).
//!
//! The live world's pack thread owns its CPU preparation outright: the [`Packer`] (its master
//! texels, stands, animals, palette, light planes), the snapshot [`Mirror`], the weather's
//! column tops and a copy of the cells' mesh classes ([`MeshPrep`]). It never touches the
//! renderer. Each snapshot it prepares becomes an immutable [`Prepared`] packet: the 8³
//! bricks whose texels changed (their bytes, or the whole volume), the slow planes whose keys
//! moved, the style table, poses and plant list, the meshes of the chunks a class change
//! reaches, the renderer calls the pack used to make itself, and what the presenter reads of
//! the packer between packs ([`Feed`]).
//!
//! The presenter alone owns the renderer, the render core and the frames. At a frame boundary
//! it takes the newest ready packet ([`Handover::take`]) and adopts it
//! ([`VoxelGpuSink::adopt`]): the bricks are copied into its own copy of the texels (`front`,
//! the twin packer's master), and the renderer stages from that copy exactly as a pack used
//! to. Adoption is a copy of the packet's bricks and the renderer's own staging; the pack's
//! work is never under the presenter's lock, and the presenter never waits for a pack.
//!
//! **No update is lost and none goes onto the wrong base.** A packet carries everything that
//! changed since the packet before it was published (its `base`). If the presenter has not
//! taken a packet by the time the next is published, the newer absorbs it
//! ([`Prepared::absorb`]): the older's bricks the newer lacks are still current (every brick
//! changed since is in the newer), its planes and meshes the newer lacks likewise, so the
//! merged packet carries everything since the older's base. The presenter adopts a packet only
//! onto the base it names ([`Handover::take`] refuses any other), and a packet it cannot stage
//! yet goes back to the slot, where a newer one absorbs it.

use super::*;
use cubarium_gpu::voxel::{BRICK, BrickOwed, Carried, PoseTable, SLOW_PLANES, VoxelStyle, PLANE_CANOPY, PLANE_GLOW, PLANE_GLYPHS, PLANE_ROOF, PLANE_SKY, PLANE_STYLES};
use cubarium_gpu::wgpu_backend::mesh_core::MeshPrep;
use cubarium_gpu::wgpu_backend::mesh_core::mesher::ChunkMesh;
use std::sync::Mutex;

/// A cell box `(origin, extent)`, as [`cubarium_gpu::wgpu_backend::mesh_core::mesher::Solid::reload`] takes it.
pub(super) type CellBox3 = ([u32; 3], [u32; 3]);

/// What changed in a cell's mesh class (terrain, or a stamped plant or animal part) since the
/// packet before: nothing, these 8³ bricks, or anywhere (a full pack).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum CoreShape {
    #[default]
    Nothing,
    Whole,
    Bricks(Vec<u32>),
}

impl CoreShape {
    /// `self` then `later`.
    pub(super) fn merge(&mut self, later: CoreShape) {
        *self = match (std::mem::take(self), later) {
            (CoreShape::Whole, _) | (_, CoreShape::Whole) => CoreShape::Whole,
            (CoreShape::Nothing, b) | (b, CoreShape::Nothing) => b,
            (CoreShape::Bricks(mut a), CoreShape::Bricks(b)) => {
                a.extend(b);
                a.sort_unstable();
                a.dedup();
                CoreShape::Bricks(a)
            }
        };
    }
}

impl CoreTerrain {
    /// `self` then `later` (a list nobody takes stops growing: whole).
    pub(super) fn merge(&mut self, later: CoreTerrain) {
        *self = match (std::mem::take(self), later) {
            (CoreTerrain::Whole, _) | (_, CoreTerrain::Whole) => CoreTerrain::Whole,
            (CoreTerrain::Nothing, b) | (b, CoreTerrain::Nothing) => b,
            (CoreTerrain::Boxes(mut a), CoreTerrain::Boxes(b)) => {
                a.extend(b);
                if a.len() > 4096 { CoreTerrain::Whole } else { CoreTerrain::Boxes(a) }
            }
        };
    }
}

/// The cell boxes of 8³ bricks `bricks` of a `w × h × d` world (texture brick numbering).
pub(super) fn brick_boxes(bricks: &[u32], w: u32, h: u32, d: u32) -> Vec<CellBox3> {
    let (bw, bh) = (w.div_ceil(BRICK), h.div_ceil(BRICK));
    bricks
        .iter()
        .map(|&b| {
            let (x, y, z) = ((b % bw) * BRICK, ((b / bw) % bh) * BRICK, (b / (bw * bh)) * BRICK);
            ([x, y, z], [BRICK.min(w - x), BRICK.min(h - y), BRICK.min(d - z)])
        })
        .collect()
}

/// What the presenter reads of the packer between packs: the twin packer's fields, as of the
/// packet ([`Packer::take_feed`]).
pub(super) struct Feed {
    candle: Option<Candle>,
    ease: Option<GlowEase>,
    vine_fades: VineFades,
    plants: Option<plants::PlantTracker>,
    effects: crate::voxel::effects::Effects,
    figure_models: FigureModels,
    fine_animals: Vec<(u64, bool)>,
    fine_bloomcrowns: Vec<u64>,
    style_overflow: u64,
    wet: bool,
    /// The lit tier's sky plane for the terrain packed is still being baked.
    pub(super) light_pending: bool,
}

/// Meshes made off the presenter, waiting for the free camera's next upload frame: the cell
/// boxes whose classes they cover and the chunk meshes, newest per chunk; or "everything"
/// (a full pack: the core classes and meshes the whole world itself, as before).
#[derive(Default)]
pub(super) struct PendingMeshes {
    pub(super) all: bool,
    pub(super) boxes: Vec<CellBox3>,
    pub(super) meshes: Vec<([u32; 3], ChunkMesh)>,
}

impl PendingMeshes {
    /// `later` on top of these: its chunk meshes replace these for the same chunk.
    fn merge(&mut self, all: bool, boxes: Vec<CellBox3>, meshes: Vec<([u32; 3], ChunkMesh)>) {
        if all {
            *self = PendingMeshes { all: true, ..PendingMeshes::default() };
            return;
        }
        if self.all {
            return;
        }
        self.boxes.extend(boxes);
        merge_meshes(&mut self.meshes, meshes);
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.all && self.boxes.is_empty() && self.meshes.is_empty()
    }
}

/// `newer` over `older`, newest per chunk, chunk order kept.
fn merge_meshes(older: &mut Vec<([u32; 3], ChunkMesh)>, newer: Vec<([u32; 3], ChunkMesh)>) {
    if older.is_empty() {
        *older = newer;
        return;
    }
    let have: rustc_hash::FxHashMap<[u32; 3], usize> = older.iter().enumerate().map(|(k, (c, _))| (*c, k)).collect();
    for (c, m) in newer {
        match have.get(&c) {
            Some(&k) => older[k].1 = m,
            None => older.push((c, m)),
        }
    }
}

/// **One prepared world packet**: see the module.
pub(super) struct Prepared {
    pub(super) generation: u64,
    /// This packet's number, and the packet whose state it applies to (0: the world as it was
    /// handed over at the split).
    pub(super) seq: u64,
    pub(super) base: u64,
    pub(super) tick: u64,
    /// Older packets this one absorbed, unadopted.
    pub(super) absorbed: u64,
    keys: [u64; SLOW_PLANES],
    /// The texels changed since `base`: the whole volume, or these bricks.
    voxels: Vec<VoxelTexel>,
    pub(super) carried: Carried,
    /// Where cells' mesh classes changed since `base`, and the meshes that made (prepared
    /// here off the presenter, for the boxes' chunks): empty on a full pack, whose `shape` is
    /// whole.
    pub(super) shape: CoreShape,
    mesh_boxes: Vec<CellBox3>,
    meshes: Vec<([u32; 3], ChunkMesh)>,
    /// The slow planes whose keys moved since `base` (roof, glyphs, sky, glow, canopy: the
    /// whole plane), by plane index; the style table travels whole in every packet.
    planes: [Option<Vec<u8>>; SLOW_PLANES],
    notes: Vec<(usize, u64, u64, Vec<cubarium_gpu::voxel::PlaneBox>)>,
    styles: Vec<VoxelStyle>,
    emit_curves: [u8; cubarium_gpu::voxel::MAX_STYLES],
    styles_key: u64,
    poses: PoseTable,
    plant_list: Option<cubarium_gpu::plants::PlantList>,
    /// The figure models not yet on the GPU (`first`, cells), the tick and the specs.
    figure_put: Option<(usize, Vec<cubarium_gpu::figures::FigureVoxel>)>,
    figure_push: Option<(u64, Vec<Spec>)>,
    fresh_sky: bool,
    restore_sky: bool,
    sunvis: Option<Snapshot>,
    weather: (f32, f32),
    fog_floor: Option<f32>,
    set_weather: Option<cubarium_gpu::weather::Weather>,
    pub(super) core_terrain: CoreTerrain,
    pub(super) feed: Feed,
    /// The pack's CPU milliseconds.
    pub(super) pack_ms: f64,
}

impl Prepared {
    /// Take in `older`, a packet published before this one and never adopted, so this one
    /// carries everything since `older`'s base. Its bricks this one lacks are current (every
    /// brick changed after `older` was published is in this one), as are its planes and
    /// chunk meshes this one lacks; its figure models come before this one's.
    pub(super) fn absorb(&mut self, mut older: Prepared, dims: (u32, u32, u32)) {
        let (w, h, d) = dims;
        cubarium_gpu::voxel::carry_displaced(&mut older.voxels, &older.carried, &mut self.voxels, &mut self.carried, w, h, d);
        self.base = older.base;
        self.absorbed += 1 + older.absorbed;
        let mut shape = older.shape;
        shape.merge(std::mem::take(&mut self.shape));
        self.shape = shape;
        if self.shape == CoreShape::Whole {
            self.mesh_boxes.clear();
            self.meshes.clear();
        } else {
            let mut boxes = older.mesh_boxes;
            boxes.append(&mut self.mesh_boxes);
            self.mesh_boxes = boxes;
            let mut meshes = older.meshes;
            merge_meshes(&mut meshes, std::mem::take(&mut self.meshes));
            self.meshes = meshes;
        }
        for (mine, theirs) in self.planes.iter_mut().zip(older.planes) {
            if mine.is_none() {
                *mine = theirs;
            }
        }
        let mut notes = older.notes;
        notes.append(&mut self.notes);
        self.notes = notes;
        self.figure_put = match (older.figure_put, self.figure_put.take()) {
            (Some((first, mut a)), Some((_, b))) => {
                a.extend(b);
                Some((first, a))
            }
            (a, b) => b.or(a),
        };
        if self.figure_push.is_none() {
            self.figure_push = older.figure_push;
        }
        self.fresh_sky |= older.fresh_sky;
        self.restore_sky |= older.restore_sky;
        if self.sunvis.is_none() {
            self.sunvis = older.sunvis;
        }
        if self.fog_floor.is_none() {
            self.fog_floor = older.fog_floor;
        }
        let mut terrain = older.core_terrain;
        terrain.merge(std::mem::take(&mut self.core_terrain));
        self.core_terrain = terrain;
        self.pack_ms += older.pack_ms;
    }
}

/// The slot one packet waits in between the pack thread and the presenter.
#[derive(Default)]
pub(super) struct Handover {
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    packet: Option<Box<Prepared>>,
    generation: u64,
    /// The last packet published (taken or not), and the dims packets absorb at.
    last: u64,
    dims: (u32, u32, u32),
    /// Packets absorbed unadopted, over the run.
    absorbed: u64,
}

impl Handover {
    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new world's packets from now on (its seq numbers start again at 1, its base at 0).
    pub(super) fn reset(&self, generation: u64, dims: (u32, u32, u32)) {
        let mut s = self.lock();
        *s = Slot { generation, dims, absorbed: s.absorbed, ..Slot::default() };
    }

    /// The pack thread: publish `p`, absorbing a packet still waiting. Its seq and base are
    /// set here. A packet of another world than the slot's is dropped.
    pub(super) fn publish(&self, mut p: Box<Prepared>) {
        let mut s = self.lock();
        if p.generation != s.generation {
            return;
        }
        s.last += 1;
        p.seq = s.last;
        p.base = s.last - 1;
        if let Some(old) = s.packet.take() {
            s.absorbed += 1;
            p.absorb(*old, s.dims);
        }
        s.packet = Some(p);
    }

    /// The presenter: the waiting packet of world `generation` if it applies to `adopted`
    /// (the last packet adopted). A packet on another base is never handed out.
    pub(super) fn take(&self, generation: u64, adopted: u64) -> Option<Box<Prepared>> {
        let mut s = self.lock();
        if s.generation != generation || s.packet.as_ref().is_none_or(|p| p.base != adopted) {
            return None;
        }
        s.packet.take()
    }

    /// The presenter could not stage `p` yet: back into the slot, where a newer packet
    /// absorbs it (or it waits to be taken again).
    pub(super) fn give_back(&self, p: Box<Prepared>) {
        let mut s = self.lock();
        if p.generation != s.generation {
            return;
        }
        match s.packet.take() {
            Some(mut newer) => {
                let dims = s.dims;
                newer.absorb(*p, dims);
                s.packet = Some(newer);
            }
            None => s.packet = Some(p),
        }
    }

    /// Whether a packet waits (tests).
    #[cfg(test)]
    pub(super) fn waiting(&self) -> bool {
        self.lock().packet.is_some()
    }

    /// Packets absorbed unadopted over the run.
    pub(super) fn absorbed(&self) -> u64 {
        self.lock().absorbed
    }
}

/// What the pack thread reads of the presenter's side each pack.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PrepCtx {
    /// The frame clock, seconds of sim time (the candles' light, the sun-visibility bake).
    pub(super) clock_s: f64,
    /// The light shafts' bake is still pending (founding waits for it too).
    pub(super) sunvis_pending: bool,
    /// The light shafts want a world snapshot for a rebake.
    pub(super) sunvis_wants_world: bool,
}

/// The outcome of one preparation.
pub(super) enum Prep {
    Ready(Box<Prepared>),
    /// The founding frame waits for the sky plane: nothing prepared, the snapshot stays owed.
    AwaitingLight,
}

/// **The pack thread's own state**: see the module.
pub(super) struct PackSide {
    pub(super) packer: Packer,
    mirror: Mirror,
    params: VoxelParams,
    tops: (Option<u64>, Vec<u16>),
    awaiting_light: bool,
    /// The bricks changed since the last packet was published.
    owed: BrickOwed,
    /// Each slow plane's key as last published.
    sent: [u64; SLOW_PLANES],
    mesh: Option<MeshPrep>,
    /// The renderer draws plants as models (its plant pass takes a list).
    plant_list: bool,
    figures: bool,
    weather_preview: bool,
    force_rain: bool,
    pub(super) generation: u64,
    /// Preparations made over the run.
    pub(super) prepared: u64,
}

impl PackSide {
    pub(super) fn params(&self) -> VoxelParams {
        self.params
    }

    /// Wait up to `timeout` for the sky plane being baked (tests: a prepared packet that
    /// still waits for its light is prepared again once it lands).
    #[cfg(test)]
    pub(super) fn wait_sky(&mut self, timeout: Duration) -> bool {
        match self.packer.light.as_mut() {
            Some(l) if !l.current => l.worker.wait(timeout),
            _ => true,
        }
    }

    /// Send every slow plane again with the next packet (the renderer's store lost them).
    pub(super) fn resend_planes(&mut self) {
        self.sent = [u64::MAX; SLOW_PLANES];
    }

    /// The flora stand drawn in cell `(x, y, z)` as of the last preparation (PICK-STAND).
    pub(super) fn stand_at(&self, cell: [u32; 3]) -> Option<u64> {
        self.packer.stands.owner_id(i64::from(cell[0]), cell[1], cell[2])
    }

    /// The animals' cells as of the last preparation, for the pick map.
    pub(super) fn animal_cells(&self) -> Vec<((u32, u32, u32), u64)> {
        self.packer.animals.owned_cells()
    }

    /// The particle settings from now on (the pack's own effects).
    pub(super) fn set_particles(&mut self, config: crate::voxel::effects::ParticleConfig, now: f64) {
        self.packer.effects.set_config(config, now);
    }

    /// Prepare `snap` (its tick) into a packet: everything [`Stager::stage`] does but the
    /// renderer's part, which the packet carries.
    pub(super) fn prepare(&mut self, snap: &mut PackSnapshot, ctx: PrepCtx) -> Prep {
        let started = Instant::now();
        self.mirror.apply(snap);
        let p = self.params;
        let (w, h, d) = (p.width, p.height, p.depth);
        let (view, flora, fauna) = self.mirror.views(snap);
        let hint = self.mirror.hint(snap);
        super::super::pack_timer::start();
        let packer = &mut self.packer;
        let candle_s = if ctx.clock_s > 0.0 { ctx.clock_s } else { view.tick as f64 / f64::from(cubarium_voxel::TICK_HZ) };
        let keys = packer.prepare_with(&view, flora, fauna, candle_s, hint);
        let fresh_sky = std::mem::take(&mut packer.fresh_sky);
        let sunvis = ctx.sunvis_wants_world.then(|| {
            let canopy = packer.light.as_ref().map(|l| &l.canopy);
            Snapshot::of(&view, &packer.stands, &packer.animals, canopy, p.drape_cords.on())
        });
        let mut restore_sky = false;
        if self.awaiting_light {
            if packer.light_pending() || ctx.sunvis_pending {
                return Prep::AwaitingLight;
            }
            self.awaiting_light = false;
            restore_sky = true;
        }
        let (figure_put, figure_push) = if self.figures {
            let (first, cells) = packer.figure_models.pending();
            let put = (!cells.is_empty()).then(|| (first, cells.to_vec()));
            packer.figure_models.uploaded();
            (put, Some((view.tick, packer.figure_specs.clone())))
        } else {
            (None, None)
        };
        lap!("sunvis");
        let notes: Vec<_> = packer.plane_notes.drain(..).collect();
        let mut voxels = Vec::new();
        let mut carried = Carried::default();
        let mut styles = vec![VoxelStyle::default(); cubarium_gpu::voxel::MAX_STYLES];
        let mut emit_curves = [0u8; cubarium_gpu::voxel::MAX_STYLES];
        let mut styles_key = 0;
        let mut poses = PoseTable::EMPTY;
        let mut plant_list = self.plant_list.then(cubarium_gpu::plants::PlantList::default);
        // The classes the presenter's meshes were made from: this fill's changes are found
        // against them (built once, before the first change-only fill).
        if self.mesh.is_none() && !packer.delta.full {
            let cells: &[[u8; 4]] = bytemuck::cast_slice(&packer.delta.master);
            self.mesh = Some(MeshPrep::new([w, h, d], p.wrap_z, cells));
        }
        let mut nothing: [u8; 0] = [];
        let (mut n1, mut n2, mut n3, mut n4) = ([0u8; 0], [0u8; 0], [0u8; 0], [0u8; 0]);
        packer.delta.shape.clear();
        packer.fill_with(
            &view,
            w,
            h,
            d,
            VoxelStaging {
                plants: plant_list.as_mut(),
                voxels: &mut voxels,
                roof: &mut nothing,
                styles: &mut styles,
                glyphs: &mut n1,
                sky: &mut n2,
                canopy: &mut n3,
                glow: &mut n4,
                poses: &mut poses,
                emit_curves: &mut emit_curves,
                write: [false; SLOW_PLANES],
                regions: Default::default(),
                owed: &mut self.owed,
                carried: &mut carried,
                styles_key: &mut styles_key,
            },
            hint,
        );
        // The free camera's own shape list is the sink's (tools); the packets carry this one's.
        packer.core_shape = CoreShape::Nothing;
        // Published: what this packet carries is owed no more (a packet absorbed later carries
        // its bricks on in the newer one, `Prepared::absorb`).
        self.owed.taken(&carried);
        lap!("stage");
        // The slow planes whose keys moved since the last packet (whole: they move with the
        // terrain or a bake, not every tick).
        let mut planes: [Option<Vec<u8>>; SLOW_PLANES] = Default::default();
        for (i, plane) in planes.iter_mut().enumerate() {
            if i == PLANE_STYLES || keys[i] == self.sent[i] {
                continue;
            }
            let src: Option<&[u8]> = match i {
                PLANE_ROOF => Some(&packer.roof),
                PLANE_GLYPHS => Some(&packer.glyphs),
                PLANE_SKY => packer.light.as_ref().map(|l| l.sky.as_slice()),
                PLANE_CANOPY => packer.light.as_ref().map(|l| l.canopy_plane.as_slice()),
                PLANE_GLOW => packer.light.as_ref().map(|l| if packer.incremental { l.glow_set.bytes.as_slice() } else { l.glow.bytes.as_slice() }),
                _ => None,
            };
            if let Some(src) = src {
                *plane = Some(src.to_vec());
            }
            self.sent[i] = keys[i];
        }
        // The mesh classes (Astra flaw 4): a full pack classes everything again; otherwise only
        // the bricks where a cell's class changed (terrain, or a stamped part), meshed here.
        let full = packer.delta.last_full;
        let cells: &[[u8; 4]] = bytemuck::cast_slice(&packer.delta.master);
        let (shape, mesh_boxes, meshes) = if full {
            self.mesh = Some(MeshPrep::new([w, h, d], p.wrap_z, cells));
            (CoreShape::Whole, Vec::new(), Vec::new())
        } else {
            let mut bricks = std::mem::take(&mut packer.delta.shape);
            bricks.sort_unstable();
            bricks.dedup();
            if bricks.is_empty() {
                (CoreShape::Nothing, Vec::new(), Vec::new())
            } else {
                let boxes = brick_boxes(&bricks, w, h, d);
                let meshes = match self.mesh.as_mut() {
                    Some(mesh) => mesh.update(cells, &boxes),
                    None => Vec::new(),
                };
                (CoreShape::Bricks(bricks), boxes, meshes)
            }
        };
        lap!("meshes");
        let atmosphere = if p.sky_gradient && view.atmosphere_m3 > 0.0 { (view.atmosphere_m3 as f32 / 1.5).clamp(0.1, 1.0) } else { 0.0 };
        let raining = view.is_raining() && !self.weather_preview;
        let rain_tick = if p.sky_gradient && (raining || self.force_rain) { view.tick as f32 } else { 0.0 };
        let mut fog_floor = None;
        if self.tops.0 != Some(view.terrain_version) {
            let n = (p.width * p.depth) as usize;
            let floor = match &packer.tops_patch {
                Some((from, to, cols)) if self.tops.0 == Some(*from) && *to == view.terrain_version && self.tops.1.len() == n => {
                    super::super::weather::patch_column_tops(&view, &mut self.tops.1, cols)
                }
                _ => {
                    let (tops, floor) = super::super::weather::column_tops(&view);
                    self.tops.1 = tops;
                    floor
                }
            };
            self.tops.0 = Some(view.terrain_version);
            fog_floor = Some(floor);
        }
        let set_weather = (!self.weather_preview).then(|| {
            let mut wv = view.weather;
            if self.force_rain && wv.mode == cubarium_voxel::weather::RainMode::Clear {
                wv.mode = cubarium_voxel::weather::RainMode::Shower;
                wv.rain_m_per_s = cubarium_gpu::weather::R0;
            }
            let tops = &self.tops.1;
            super::super::weather::weather_of(&wv, |x, z| super::super::weather::top_of(tops, p.width, x, z))
        });
        lap!("weather");
        let tick = view.tick;
        let core_terrain = packer.take_core_terrain();
        let feed = packer.take_feed();
        self.mirror.packed();
        self.prepared += 1;
        Prep::Ready(Box::new(Prepared {
            generation: self.generation,
            seq: 0,
            base: 0,
            tick,
            absorbed: 0,
            keys,
            voxels,
            carried,
            shape,
            mesh_boxes,
            meshes,
            planes,
            notes,
            styles,
            emit_curves,
            styles_key,
            poses,
            plant_list,
            figure_put,
            figure_push,
            fresh_sky,
            restore_sky,
            sunvis,
            weather: (atmosphere, rain_tick),
            fog_floor,
            set_weather,
            core_terrain,
            feed,
            pack_ms: started.elapsed().as_secs_f64() * 1e3,
        }))
    }
}

impl Packer {
    /// What the presenter reads of this packer between packs, as of now ([`Feed`]).
    pub(super) fn take_feed(&self) -> Feed {
        Feed {
            candle: self.candle,
            ease: self.ease.clone(),
            vine_fades: self.vine_fades.clone(),
            plants: self.plants.as_ref().map(|t| t.presenter_copy()),
            effects: self.effects.clone(),
            figure_models: self.figure_models.clone(),
            fine_animals: self.fine_animals.clone(),
            fine_bloomcrowns: self.fine_bloomcrowns.clone(),
            style_overflow: self.style_overflow,
            wet: self.wet,
            light_pending: self.light_pending(),
        }
    }

    /// The presenter's twin of this packer once the pack thread owns it (RB-UNTANGLE): no
    /// light planes, stand or animal grids of its own (a one-cell world's), but this packer's
    /// texels (`front`: what the renderer stages from from now on) and what the presenter reads
    /// between packs, taken in from each packet adopted ([`Packer::put_feed`]).
    fn twin(&self, p: &VoxelParams) -> Packer {
        let tiny = VoxelParams { width: 1, height: 1, depth: 1, lit: false, ..*p };
        let mut t = Packer::new(&tiny, self.models.clone(), self.vine_tiles, self.species.clone(), Emission::OFF);
        t.light = None;
        t.figures = self.figures;
        t.incremental = self.incremental;
        t.delta.master = self.delta.master.clone();
        t.delta.full = false;
        t.put_feed(self.take_feed());
        t
    }

    /// Take in a packet's [`Feed`] (the twin).
    fn put_feed(&mut self, f: Feed) {
        self.candle = f.candle;
        self.ease = f.ease;
        self.vine_fades = f.vine_fades;
        self.plants = f.plants;
        self.effects = f.effects;
        self.figure_models = f.figure_models;
        self.fine_animals = f.fine_animals;
        self.fine_bloomcrowns = f.fine_bloomcrowns;
        self.style_overflow = f.style_overflow;
        self.wet = f.wet;
    }
}

/// The presenter's side of a split sink ([`VoxelGpuSink::split_pack_side`]).
#[derive(Default)]
pub(super) struct Split {
    /// The last packet adopted (0: the world handed over at the split).
    pub(super) adopted: u64,
    pub(super) light_pending: bool,
    pub(super) meshes: PendingMeshes,
    /// Adoptions, and their presenter milliseconds (sum, max).
    pub(super) adoptions: u64,
    pub(super) adopt_ms: f64,
    pub(super) adopt_max_ms: f64,
}

/// Why a packet was not adopted.
pub(super) enum Refused {
    /// The renderer has no staging buffer free yet: try again next frame.
    NoBuffer(Box<Prepared>),
    /// A slow plane the renderer's store lacks is not in the packet (the renderer was
    /// replaced): the pack must send its planes again.
    PlanesMissing(Box<Prepared>),
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// RB-UNTANGLE: hand the pack's own state to a pack thread for good: the packer (as
    /// staged so far), the mirror, the column tops, the founding wait. The sink keeps a twin
    /// packer holding the texels and what the presenter reads ([`Packer::twin`]), and from
    /// now on takes the world only by [`Self::adopt`].
    pub(super) fn split_pack_side(&mut self, generation: u64) -> PackSide {
        let p = self.renderer.params();
        let twin = self.packer.twin(&p);
        let packer = std::mem::replace(&mut self.packer, twin);
        let mirror = std::mem::take(&mut self.mirror);
        let tops = std::mem::take(&mut self.tops);
        self.tops = (tops.0, tops.1.clone());
        self.split = Some(Split { light_pending: packer.light_pending(), ..Split::default() });
        let mut owed = BrickOwed::new(p.width, p.height, p.depth);
        // Nothing owed yet: the twin's texels are the packer's.
        owed.taken(&Carried { full: true, bricks: Vec::new() });
        PackSide {
            mesh: None,
            packer,
            mirror,
            params: p,
            tops,
            awaiting_light: self.awaiting_light,
            owed,
            sent: self.renderer.store_keys(),
            plant_list: self.renderer.has_plant_pass(),
            figures: self.figure_track.is_some(),
            weather_preview: self.weather_preview.is_some(),
            force_rain: self.force_rain,
            generation,
            prepared: 0,
        }
    }

    /// Whether this sink's pack runs on a pack thread of its own ([`Self::split_pack_side`]).
    pub(super) fn split(&self) -> Option<&Split> {
        self.split.as_ref()
    }

    /// RB-UNTANGLE: adopt packet `p` at a frame boundary (the presenter): its bricks into the
    /// texels, then the renderer staged from them exactly as [`Stager::stage`] stages a pack.
    /// Refused (handed back) when the renderer has no staging buffer free.
    pub(super) fn adopt(&mut self, mut p: Box<Prepared>) -> std::result::Result<(), Refused> {
        let started = Instant::now();
        if !self.renderer.can_stage() {
            self.packs_skipped += 1;
            return Err(Refused::NoBuffer(p));
        }
        let lacks = self.renderer.store_lacks(p.keys);
        if lacks.iter().enumerate().any(|(i, &l)| l && i != PLANE_STYLES && p.planes[i].is_none()) {
            return Err(Refused::PlanesMissing(p));
        }
        let rp = self.renderer.params();
        let (w, h, d) = (rp.width, rp.height, rp.depth);
        // The texels: the packet's bricks over the front copy (a whole volume swaps in).
        let front = &mut self.packer.delta.master;
        if p.carried.full {
            std::mem::swap(front, &mut p.voxels);
        } else {
            cubarium_gpu::voxel::apply_upload(&p.voxels, &p.carried, w, h, d, front);
        }
        // The renderer, in `Stager::stage`'s order.
        if p.fresh_sky && self.sky_fade_s > 0.0 && self.frames > 0 {
            self.renderer.set_sky_lift(1.0);
            self.sky_fade = Some(self.presenter_now.unwrap_or_else(Instant::now));
        }
        if let Some(sv) = self.sunvis.as_mut() {
            sv.after_pack_with(self.clock_s, rp.sun, p.sunvis.take(), &mut self.renderer);
        }
        if p.restore_sky {
            self.awaiting_light = false;
            if let Err(e) = restore_sky(&mut self.founding_sky, &mut self.renderer) {
                eprintln!("cubarium voxel: restoring the sky after founding: {e:#}");
            }
        }
        if let Some(track) = self.figure_track.as_mut() {
            if let Some((first, cells)) = p.figure_put.take()
                && !self.renderer.put_figure_models(first, &cells)
            {
                eprintln!("cubarium voxel: the model pass is full; new animal models are not drawn");
            }
            if let Some((tick, specs)) = p.figure_push.take() {
                track.push(tick, &specs, self.clock_s);
            }
            self.figure_tick = None;
        }
        for (plane, from, to, boxes) in p.notes.drain(..) {
            self.renderer.note_plane_change(plane, from, to, boxes);
        }
        let front = &self.packer.delta.master;
        let packet = &mut *p;
        self.renderer.stage(packet.keys, |out| {
            if packet.carried.full {
                out.owed.mark_full();
            } else {
                for &b in &packet.carried.bricks {
                    out.owed.mark(b);
                }
            }
            if let (Some(dst), Some(list)) = (out.plants, packet.plant_list.as_mut()) {
                std::mem::swap(dst, list);
            }
            *out.poses = packet.poses;
            out.styles.copy_from_slice(&packet.styles[..out.styles.len()]);
            *out.emit_curves = packet.emit_curves;
            *out.styles_key = packet.styles_key;
            let regions = &out.regions;
            for (i, dst) in [(PLANE_ROOF, &mut *out.roof), (PLANE_GLYPHS, &mut *out.glyphs), (PLANE_SKY, &mut *out.sky), (PLANE_CANOPY, &mut *out.canopy), (PLANE_GLOW, &mut *out.glow)] {
                if !out.write[i] {
                    continue;
                }
                let Some(src) = &packet.planes[i] else { continue };
                match &regions[i] {
                    Some(boxes) if i == PLANE_ROOF || i == PLANE_SKY => boxes.iter().for_each(|b| b.copy(w, h, dst, src)),
                    _ => dst.copy_from_slice(src),
                }
            }
            cubarium_gpu::voxel::write_upload(front, w, h, d, out.owed, out.voxels, out.carried);
        });
        self.renderer.update_weather(p.weather.0, p.weather.1);
        if let Some(floor) = p.fog_floor {
            self.renderer.set_fog_floor(floor);
        }
        if let Some(weather) = p.set_weather {
            self.renderer.set_weather(weather);
        }
        self.renderer.set_water_visible(p.feed.wet);
        self.ticks_staged += 1;
        self.staged_tick = Some(p.tick);
        // What the presenter reads between packs, and what the free camera's core takes with
        // the next upload.
        let feed = std::mem::replace(&mut p.feed, Packer::new_feed_placeholder());
        let light_pending = feed.light_pending;
        self.packer.put_feed(feed);
        self.packer.core_terrain.merge(std::mem::take(&mut p.core_terrain));
        let split = self.split.get_or_insert_with(Split::default);
        split.light_pending = light_pending;
        split.adopted = p.seq;
        split.meshes.merge(p.shape == CoreShape::Whole, std::mem::take(&mut p.mesh_boxes), std::mem::take(&mut p.meshes));
        let ms = started.elapsed().as_secs_f64() * 1e3;
        split.adoptions += 1;
        split.adopt_ms += ms;
        split.adopt_max_ms = split.adopt_max_ms.max(ms);
        self.pack_ms += p.pack_ms;
        self.last_pack_ms = p.pack_ms;
        Ok(())
    }
}

impl Packer {
    /// An empty [`Feed`], to move a packet's out of it.
    fn new_feed_placeholder() -> Feed {
        Feed {
            candle: None,
            ease: None,
            vine_fades: VineFades::default(),
            plants: None,
            effects: Default::default(),
            figure_models: FigureModels::default(),
            fine_animals: Vec::new(),
            fine_bloomcrowns: Vec::new(),
            style_overflow: 0,
            wet: false,
            light_pending: false,
        }
    }
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// The meshes the pack thread made since the free camera's core last took them (a split
    /// sink), or `None`.
    pub(super) fn take_prepared_meshes(&mut self) -> Option<PendingMeshes> {
        let s = self.split.as_mut()?;
        (!s.meshes.is_empty()).then(|| std::mem::take(&mut s.meshes))
    }
}

#[cfg(test)]
impl Prepared {
    /// A packet of world `generation` carrying `voxels` as `carried` says, and nothing else.
    pub(super) fn bare(generation: u64, voxels: Vec<VoxelTexel>, carried: Carried) -> Prepared {
        Prepared {
            generation,
            seq: 0,
            base: 0,
            tick: 0,
            absorbed: 0,
            keys: [0; SLOW_PLANES],
            voxels,
            carried,
            shape: CoreShape::Nothing,
            mesh_boxes: Vec::new(),
            meshes: Vec::new(),
            planes: Default::default(),
            notes: Vec::new(),
            styles: Vec::new(),
            emit_curves: [0; cubarium_gpu::voxel::MAX_STYLES],
            styles_key: 0,
            poses: PoseTable::EMPTY,
            plant_list: None,
            figure_put: None,
            figure_push: None,
            fresh_sky: false,
            restore_sky: false,
            sunvis: None,
            weather: (0.0, 0.0),
            fog_floor: None,
            set_weather: None,
            core_terrain: CoreTerrain::Nothing,
            feed: Packer::new_feed_placeholder(),
            pack_ms: 0.0,
        }
    }

    /// The packet's texels, for checks.
    pub(super) fn voxels(&self) -> &[VoxelTexel] {
        &self.voxels
    }

    /// Its prepared meshes, for checks.
    pub(super) fn meshes(&self) -> &[([u32; 3], ChunkMesh)] {
        &self.meshes
    }

    pub(super) fn set_shape(&mut self, shape: CoreShape, boxes: Vec<CellBox3>, meshes: Vec<([u32; 3], ChunkMesh)>) {
        self.shape = shape;
        self.mesh_boxes = boxes;
        self.meshes = meshes;
    }

    pub(super) fn set_plane(&mut self, i: usize, bytes: Vec<u8>) {
        self.planes[i] = Some(bytes);
    }

    pub(super) fn plane(&self, i: usize) -> Option<&[u8]> {
        self.planes[i].as_deref()
    }
}

/// The hand-over's mechanism on explicit packets (CPU).
#[cfg(test)]
#[path = "prepared_tests.rs"]
mod prepared_tests;
