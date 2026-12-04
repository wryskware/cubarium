//! **The GPU water leg** for a `cubarium_voxel::World`: what the CPU's substeps do
//! (`water::rain`, `evaporate`, then `substeps` × (`infiltrate`, `fall`, `exchange`)), done by
//! [`GpuWater`] against the world's own water, which the readback keeps whole. The caller runs
//! the slow phases after it (`water::slow_phases`), as after the CPU's substeps.
//!
//! One [`GpuLeg::step`]:
//! 1. the state on the device follows the world: a new world (another journal), a new grid or a
//!    capacity outgrown uploads everything; a terrain edit re-sends the geometry and the
//!    infiltration table; otherwise only the cells the CPU wrote since the last readback go up
//!    (the free water's change journal, `water::gpu::writes`);
//! 2. the tick's weather, evaporation and spring wants on the CPU (`water::gpu::begin`);
//! 3. the GPU tick and its one readback, scattered into the world (`water::gpu::Mirror`);
//! 4. the journal's key, so the next step sends only what the CPU writes after this point;
//! 5. the reservations settled (`water::gpu::finish`).

use anyhow::{Result, bail};
use cubarium_voxel::World;
use cubarium_voxel::water::gpu as bridge;

use crate::{Gpu, GpuWater, Infil, Options, Rules, Terrain, Tick, TickIn};

/// The GPU backend's state for one world at a time.
pub struct GpuLeg {
    gpu: Gpu,
    water: Option<GpuWater>,
    /// The world the device state follows: its journal's identity and terrain version.
    journal: u64,
    terrain: u64,
    infil: bridge::Infiltration,
    key: Option<(u64, u64)>,
    rooms: bridge::RoomCache,
    /// Options for a new state (sized from the world when `None`).
    opts: Option<Options>,
    /// The open budget's rain a sky cell, the fraction of a unit `rain_open_units` floored away,
    /// carried from tick to tick (so the rain over a run is the CPU's to a unit a column).
    rain_carry: f64,
    /// Ticks stepped, and full uploads made.
    pub ticks: u64,
    pub uploads: u64,
}

/// Why a step did not run on the GPU: the world asks for what it does not run.
#[derive(Debug)]
pub struct Unsupported(pub &'static str);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the GPU water backend does not run this world: {}", self.0)
    }
}

impl std::error::Error for Unsupported {}

struct FrozenReader<'a> {
    before: Option<bridge::BeforeWater>,
    reader: Option<&'a mut dyn FnMut(&World)>,
}

impl FrozenReader<'_> {
    fn run(&mut self, w: &mut World) {
        if let (Some(mut before), Some(read)) = (self.before.take(), self.reader.take()) {
            before.read(w, read);
        }
    }

    /// GPU-BOOKENDS: `device` on another thread while the reader takes its turn on the frozen
    /// world, both reading it shared; with no reader (or one that already ran), `device` alone
    /// on this thread.
    fn beside<R: Send>(&mut self, w: &mut World, device: impl FnOnce(&World) -> R + Send) -> R {
        match (self.before.take(), self.reader.take()) {
            (Some(mut before), Some(read)) => before.read_beside(w, read, device),
            (before, reader) => {
                self.before = before;
                self.reader = reader;
                device(w)
            }
        }
    }
}

impl GpuLeg {
    /// Open the device ([`Gpu::open`]): fails where no adapter has what the kernels need.
    pub fn open() -> Result<GpuLeg> {
        Ok(GpuLeg::with(Gpu::open(false)?))
    }

    pub fn with(gpu: Gpu) -> GpuLeg {
        GpuLeg {
            gpu,
            water: None,
            journal: 0,
            terrain: 0,
            infil: bridge::Infiltration::default(),
            key: None,
            rooms: bridge::RoomCache::default(),
            opts: None,
            rain_carry: 0.5,
            ticks: 0,
            uploads: 0,
        }
    }

    /// The options a new device state is laid out with (default: sized from the world).
    pub fn set_options(&mut self, opts: Option<Options>) {
        self.opts = opts;
        self.water = None;
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    pub fn water(&self) -> Option<&GpuWater> {
        self.water.as_ref()
    }

    /// Forget the device state: the next step uploads everything.
    pub fn reset(&mut self) {
        self.water = None;
        self.key = None;
    }

    fn rules(w: &World) -> Rules {
        let p = bridge::params(w);
        Rules {
            pipes: p.pipes,
            dt: p.dt,
            substeps: p.substeps,
            min_spread_units: p.min_spread_units,
            transfer_cap: p.transfer_cap,
            pool_cap: p.pool_cap,
        }
    }

    fn infil(&self) -> Infil<'_> {
        Infil {
            offsets: &self.infil.offsets,
            rows: &self.infil.rows,
            flux: &self.infil.flux,
        }
    }

    /// Bring the device state to the world as it stands.
    fn follow(&mut self, w: &mut World, mut before: Option<&mut bridge::BeforeWater>) -> Result<(Vec<[u32; 3]>, Vec<[u32; 2]>)> {
        let rules = Self::rules(w);
        let journal = w.free_water_journal().id();
        let grid = w.config().water_grid();
        let fresh = self.water.as_ref().is_none_or(|g| g.grid() != grid) || journal != self.journal;
        if fresh {
            self.water = None;
            let geo = bridge::geometry(w);
            let terrain = Terrain::from_masks(geo.grid, geo.void, geo.soil, geo.sky);
            self.terrain = geo.version;
            self.infil = bridge::infiltration(w);
            let fills = bridge::fills_for_upload(w, before.as_deref_mut());
            let (q, speed) = bridge::pipe_state(w);
            let c = w.config();
            let opts = self.opts.unwrap_or_else(|| {
                let mut o = Options::for_world(grid.plane(), grid.height, c.pipes.max_steps);
                // `CUBARIUM_WATER_GPU_PROFILE=1`: per-kernel timestamps (`Tick::kernels`).
                o.profile = std::env::var("CUBARIUM_WATER_GPU_PROFILE").is_ok_and(|v| v == "1");
                // `CUBARIUM_WATER_GPU_AUDIT=1`: where the water went (`Tick::audit`).
                o.audit = std::env::var("CUBARIUM_WATER_GPU_AUDIT").is_ok_and(|v| v == "1");
                o
            });
            self.water = Some(GpuWater::new(&self.gpu, &terrain, rules, &fills, &q, speed, self.infil(), opts)?);
            self.journal = journal;
            self.uploads += 1;
            return Ok((Vec::new(), Vec::new()));
        }
        self.water.as_mut().expect("a state").set_rules(rules)?;
        if w.terrain_version() != self.terrain {
            let geo = bridge::geometry(w);
            let terrain = Terrain::from_masks(geo.grid, geo.void, geo.soil, geo.sky);
            self.terrain = geo.version;
            self.water.as_mut().expect("a state").set_terrain(&terrain)?;
        }
        if !self.infil.is_for(w) {
            self.infil = bridge::infiltration(w);
            if !self.water.as_ref().expect("a state").infiltration_fits(self.infil.len()) {
                // A table past its region: a new state, laid out for it.
                self.water = None;
                return self.follow(w, before);
            }
            let infil = Infil {
                offsets: &self.infil.offsets,
                rows: &self.infil.rows,
                flux: &self.infil.flux,
            };
            self.water.as_mut().expect("a state").set_infiltration(infil)?;
        }
        match bridge::writes_for_upload(w, self.key, before.as_deref_mut()) {
            bridge::Writes::Cells { groups, pairs } if 3 * groups.len() + 2 * pairs.len() <= self.water.as_ref().expect("a state").options().wcap as usize => {
                Ok((groups, pairs))
            }
            _ => {
                let fills = bridge::fills_for_upload(w, before.as_deref_mut());
                let (q, speed) = bridge::pipe_state(w);
                self.water.as_mut().expect("a state").upload_all(&fills, &q, speed)?;
                self.uploads += 1;
                Ok((Vec::new(), Vec::new()))
            }
        }
    }

    /// One tick of the world's water up to its slow phases (the caller runs
    /// `water::slow_phases` after).
    ///
    /// Fails with [`Unsupported`] when the world asks for what the GPU does not run, having done
    /// nothing: the caller steps the CPU's whole leg instead. Any other error is the device's;
    /// if it comes after the tick's weather ran ([`Failed::after_weather`]), the weather's
    /// reservations were refunded and the water has not moved: the caller steps the CPU's
    /// substeps without the weather.
    pub fn step(&mut self, w: &mut World) -> Result<Tick> {
        self.step_with(w, cubarium_voxel::default_threads(), None)
    }

    /// Run a frozen-world reader after submission and before joining the device. Even a
    /// refused or failed submission gives the reader exactly one turn on the original world.
    pub fn step_with(&mut self, w: &mut World, threads: usize, reader: Option<&mut dyn FnMut(&World)>) -> Result<Tick> {
        let before = cubarium_voxel::voxel_spot!("gpu.before", { reader.as_ref().map(|_| bridge::BeforeWater::new(w)) });
        let mut frozen = FrozenReader { before, reader };
        let result = self.step_inner(w, threads, &mut frozen);
        frozen.run(w);
        result
    }

    fn step_inner(&mut self, w: &mut World, threads: usize, frozen: &mut FrozenReader<'_>) -> Result<Tick> {
        if let Some(why) = bridge::unsupported(w) {
            bail!(Unsupported(why));
        }
        // GPU-BOOKENDS: every piece of the leg before the reader starts has a `gpu.*` spot
        // (before, follow, audit, weather, sources, frozen_swap on the tick's thread; rooms,
        // upload, encode, finish_enc, submit, map beside the reader), and so has the join (wait).
        let (groups, pairs) = cubarium_voxel::voxel_spot!("gpu.follow", { self.follow(w, frozen.before.as_mut()) })?;
        // The audit's check of the mirror and the journal: the world's water as it goes up.
        let world = cubarium_voxel::voxel_spot!("gpu.audit", {
            self.water.as_ref().is_some_and(|g| g.options().audit).then(|| {
                w.view().free.iter().map(|&f| u64::from(bridge::units(f))).sum::<u64>()
            })
        });
        // The rooms are refreshed beside the reader, after the weather: the weather writes no
        // soil (its rain and springs are reserved for the device, not placed), and on the CPU's
        // order the substeps' infiltration meets the soil after the rain anyway.
        let (mut plan, pending) = cubarium_voxel::voxel_spot!("gpu.weather", { bridge::begin(w) });
        if plan.rain_open_exact > 0.0 {
            let exact = plan.rain_open_exact + self.rain_carry;
            let u = exact.floor().clamp(0.0, f64::from(bridge::ONE));
            self.rain_carry = exact - u;
            plan.rain_open_units = u as u32;
        }
        let saved_fills = frozen.before.as_ref().map(bridge::BeforeWater::saved_fills);
        match self.run(w, &plan, &groups, &pairs, threads, frozen) {
            Ok((crate::Readback { mut tick, fills, checkpoint }, placed, room_entries)) => {
                tick.overlapped_read = saved_fills.is_some();
                tick.room_entries = room_entries;
                tick.saved_fills = saved_fills.unwrap_or(0);
                let start = std::time::Instant::now();
                let plane = w.config().water_grid().plane();
                // At one delta per column or more, visiting the ordered plane costs
                // fewer visits than sorting all deltas just to select candidate columns.
                let columns = if tick.infil_units == 0 {
                    Some(Vec::new())
                } else if tick.scattered_cells >= plane {
                    None
                } else {
                    Some(cubarium_voxel::voxel_spot!("gpu.infil_columns", {
                        fills.infiltration_columns(plane, &self.infil, &tick.got)
                    }))
                };
                cubarium_voxel::voxel_spot!("gpu.mirror", { fills.scatter(w, threads) });
                tick.infiltration_columns = columns.as_ref().map_or(plane, Vec::len);
                let elapsed = start.elapsed().as_secs_f64() * 1e3;
                tick.scatter_ms += elapsed;
                tick.wall_ms += elapsed;
                self.key = Some(cubarium_voxel::voxel_spot!("gpu.seal", { bridge::key(w) }));
                if let Some(a) = tick.audit.as_mut() {
                    a.world = world;
                }
                // On a sparse tick the list already rules out a dense wet plane.
                if columns.is_none() {
                    cubarium_voxel::voxel_spot!("gpu.receipts", { self.rooms.note_receipts(&tick.got) });
                }
                let out = bridge::Outcome {
                    rain_units: tick.rain_units,
                    evap_units: tick.evap_units,
                    placed,
                    got: std::mem::take(&mut tick.got),
                    // Kept on the tick too (small): the audit books the pipes against them.
                    unplaced: tick.unplaced.clone(),
                    unplaced_rest: tick.unplaced_rest,
                    q: std::mem::take(&mut tick.q),
                    speed: tick.speed,
                };
                cubarium_voxel::voxel_spot!("gpu.settle", { bridge::finish_columns_on(w, pending, &self.infil, out, columns.as_deref(), threads) });
                if let Some(view) = checkpoint {
                    bridge::defer_pipe_state(w, tick.speed, move || {
                        bytemuck::cast_slice::<u8, [f32; 2]>(&view).iter()
                            .map(|q| (f64::from(q[0]), f64::from(q[1]))).unzip()
                    });
                }
                self.ticks += 1;
                Ok(tick)
            }
            Err(e) => {
                bridge::finish(w, pending, &self.infil, bridge::Outcome::default());
                self.reset();
                Err(e.context(Failed { after_weather: true }))
            }
        }
    }

    /// The device's part of a step: the tick on the GPU and its readback into the world. The
    /// sources past the layout's room are left out (placed 0, so refunded) and the next state is
    /// laid out for them.
    ///
    /// GPU-BOOKENDS: the rooms, the uploads, the encoding and the submission run beside the
    /// frozen reader ([`FrozenReader::beside`]): they read the world's soil only (shared, as the
    /// reader does) and write this leg's own room cache and device buffers. The join waits for
    /// both before the readback, so the readback still lands in this tick.
    fn run(
        &mut self, w: &mut World, plan: &bridge::Plan, groups: &[[u32; 3]], pairs: &[[u32; 2]], threads: usize,
        frozen: &mut FrozenReader<'_>,
    ) -> Result<(crate::Readback, Vec<u64>, usize)> {
        cubarium_voxel::voxel_seq!(seq, "gpu.sources");
        let GpuLeg { gpu, water, rooms, infil, .. } = self;
        let water = water.as_mut().expect("a state");
        let room = water.options().sources;
        let n = plan.n_sources;
        let substeps = plan.sources.len() / (n.max(1) as usize);
        let kept = n.min(room);
        let sources: Vec<[u32; 5]> = if kept == n {
            plan.sources.clone()
        } else {
            (0..substeps).flat_map(|s| plan.sources[s * n as usize..s * n as usize + kept as usize].to_vec()).collect()
        };
        #[cfg(feature = "profile")]
        drop(seq);
        let sent = frozen.beside(w, |w: &World| -> Result<(crate::Submitted, usize)> {
            let room_entries = cubarium_voxel::voxel_spot!("gpu.rooms", { rooms.refresh(w, infil, threads) });
            let input = TickIn {
                rain_units: plan.rain_units,
                rain_open_units: plan.rain_open_units,
                evap_units: plan.evap_units,
                sources: &sources,
                n_sources: kept,
                rooms: rooms.values(),
                groups,
                pairs,
            };
            Ok((water.submit(&input, true)?, room_entries))
        });
        let (sent, room_entries) = sent?;
        let result = water.collect(gpu, sent)?;
        // Kept on the tick too (small): the audit books the spring against it.
        let got = &result.tick.placed;
        let mut placed = vec![0u64; plan.sources.len()];
        for s in 0..substeps {
            for k in 0..kept as usize {
                placed[s * n as usize + k] = got[s * kept as usize + k];
            }
        }
        if kept < n {
            let mut o = water.options();
            o.sources = n.next_power_of_two();
            self.opts = Some(o);
            self.water = None;
        }
        Ok((result, placed, room_entries))
    }
}

/// A device failure inside [`GpuLeg::step`].
#[derive(Debug)]
pub struct Failed {
    /// The tick's weather ran (and was refunded): the CPU should step only the substeps.
    pub after_weather: bool,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the GPU water tick failed{}", if self.after_weather { " after the weather ran" } else { "" })
    }
}
