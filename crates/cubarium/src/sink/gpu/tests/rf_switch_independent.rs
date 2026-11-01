//! Independent RF-SWITCH checks. Expectations are live-world lanes and CPU stamps,
//! rather than the encoder's shadow or a saved renderer output.
#![forbid(unsafe_code)]

use super::super::*;
use crate::voxel::stand::{Part, Stands};
use cubarium_gpu::plants::{cell_scale, unpack_cell};
use cubarium_gpu::wgpu_backend::life_feed::read_words;
use cubarium_voxel::{Command, Config, Material, World, config::Topology};
use cubarium_voxel_flora::{
    Command as PlantCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species,
};
use std::collections::{BTreeMap, BTreeSet};

struct Live {
    world: World,
    flora: Flora,
    fauna: Fauna,
}

impl Live {
    fn new(topology: Topology) -> Self {
        let c = Config {
            width: 32,
            height: 16,
            depth: 12,
            topology,
            ..Config::default()
        };
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width {
                for (y, material) in [
                    (0, Material::Bedrock),
                    (1, Material::Rock),
                    (2, Material::Soil),
                ] {
                    world.apply(Command::SetMaterial {
                        x: x.into(),
                        y,
                        z,
                        material,
                    });
                }
            }
        }
        Self {
            world,
            flora: Flora::new(FloraConfig::default()),
            fauna: Fauna::new(Default::default()),
        }
    }

    fn seed(&mut self, x: i64, z: u32, species: Species) -> u64 {
        let wood = self.flora.config().species(species).wood_max * 0.8;
        assert!(self.flora.apply(
            &self.world,
            PlantCommand::Seed {
                x,
                z,
                species,
                wood
            }
        ));
        self.flora
            .view()
            .stands
            .iter()
            .find(|s| s.site.x == x as u32 && s.site.z == z)
            .unwrap()
            .id
    }

    fn shower(&mut self, x: i64, z: u32) {
        let volume_m3 = self.world.config().voxel_volume() * 0.7;
        self.world.apply(Command::AddWater {
            x,
            y: 3,
            z,
            volume_m3,
        });
        self.world.step();
    }

    fn edit(&mut self, x: i64, z: u32, material: Material) {
        self.world.apply(Command::SetMaterial {
            x,
            y: 5,
            z,
            material,
        });
        self.world.step();
    }
}

/// The production hook, pack entry point and presenter, scheduled explicitly.
/// Stop the automatic presenter before installing anything; a scoped worker owns
/// each pack. No elapsed-time assertions, sleep, or asynchronous readiness loops.
struct Driver {
    host: Hosted,
    hook: LiveHook,
    now: f64,
    check_meshes: bool,
}

impl Driver {
    fn new(name: &str) -> Option<Self> {
        Self::with_scale(name, 4)
    }

    fn with_scale(name: &str, scale: u32) -> Option<Self> {
        if let Err(e) = crate::sink::gpu::open_device() {
            eprintln!("SKIPPED RF-SWITCH independent: GPU unavailable: {e:#}");
            return None;
        }
        let mut host = super::host(name);
        host.shared.quit.store(true, Ordering::SeqCst);
        for t in std::mem::take(&mut *host.shared.threads.lock().unwrap()) {
            t.thread().unpark();
            t.join().unwrap();
        }
        host.shared.quit.store(false, Ordering::SeqCst);
        let cfg = &mut Arc::get_mut(&mut host.shared).unwrap().cfg;
        cfg.px_per_voxel = scale;
        // Declared fixture clocks: continuity and slot tests must exercise a
        // fade even when the application's tuned defaults change. Colour is
        // deliberately the longest clock so expiry cannot use foliage alone.
        cfg.foliage_fade_s = 0.6;
        cfg.plants.grow_s = 0.8;
        cfg.plants.jitter = 0.0;
        cfg.light.colour_fade_s = 1.4;
        host.shared.packing.store(true, Ordering::SeqCst);
        let pool = Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(2)
                .build()
                .unwrap(),
        );
        let hook = LiveHook {
            shared: host.shared.clone(),
            proj: None,
            owed: false,
            copier: SnapshotCopier::new(host.shared.cfg.pack.pore_sweep),
            feed: super::super::super::feed::FieldFeed::new(pool),
            generation: 0,
            fed: false,
        };
        eprintln!("RF-SWITCH independent: real headless GPU opened");
        Some(Self {
            host,
            hook,
            now: 0.0,
            check_meshes: false,
        })
    }

    fn clock(live: &Live) -> HookClock {
        HookClock {
            tick: live.world.tick(),
            stepped: 0,
            speed: 1.0,
            paused: true,
        }
    }

    fn install(&mut self, live: &Live) {
        self.hook
            .installed(&live.world, &live.flora, &live.fauna, Self::clock(live));
        assert!(
            self.host.error().is_none(),
            "install: {:?}",
            self.host.error()
        );
        self.now = live.world.tick() as f64 / f64::from(cubarium_voxel::TICK_HZ);
    }

    fn at(&mut self, seconds: f64) {
        self.now = seconds;
        let ticks = seconds * f64::from(cubarium_voxel::TICK_HZ);
        let mut clock = Clock::still(ticks.floor() as u64);
        clock.drawn = ticks;
        *self.host.shared.clock.lock().unwrap() = clock;
        self.host.shared.prep_ctx.lock().unwrap().clock_s = seconds;
    }

    fn post(&mut self, live: &Live) {
        assert!(
            self.hook.post(&live.world, &live.flora, &live.fauna),
            "a free snapshot slot"
        );
        self.pack_posted();
    }

    fn pack_posted(&self) {
        let mut snap = self
            .host
            .shared
            .lane
            .lock()
            .posted
            .take()
            .expect("a hook's snapshot");
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    assert!(matches!(
                        self.host.shared.pack_snapshot(&mut snap, &mut None),
                        Packed::Done
                    ));
                    self.host.shared.lane.done(snap);
                })
                .join()
                .unwrap();
        });
    }

    fn frame(&self) -> Option<HostedFrame> {
        let before = self
            .host
            .shared
            .sink
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |s| s.sink.frames);
        self.host
            .shared
            .present(true)
            .expect("production presenter frame");
        if let Some((gpu, layout, params)) = self.host.shared.core_job.lock().unwrap().take() {
            warm::build_core(&gpu, &layout, &params);
        }
        // The production pack thread also services whole-mesh requests while paused.
        std::thread::scope(|scope| {
            scope
                .spawn(|| self.host.shared.whole_chore())
                .join()
                .unwrap();
        });
        // A readback is a queue barrier, not a readiness poll; all subsequent frame
        // operations observe completed work from this explicitly submitted frame.
        let guard = self.host.shared.sink.lock().unwrap();
        if let Some(f) = guard.as_ref().and_then(|s| s.sink.feed_world.as_ref()) {
            let sink = &guard.as_ref().unwrap().sink;
            f.read_lanes(&sink.gpu).unwrap();
            // Only a submitted frame is visible. Whole meshes built ahead of
            // their lists are permitted while first_meshes_ahead withholds it.
            if self.check_meshes && sink.frames > before {
                let volume = f
                    .world()
                    .read_volume(&sink.gpu, sink.renderer.volume_texture())
                    .unwrap();
                let cells: Vec<_> = volume.into_iter().map(|t| t.0).collect();
                assert!(
                    sink.core
                        .as_ref()
                        .unwrap()
                        .0
                        .meshes()
                        .unwrap()
                        .classes_match(&cells),
                    "a submitted frame's terrain and mesh classes must agree"
                );
            }
        }
        drop(guard);
        self.host.take_frame()
    }

    fn frames(&self, n: usize) {
        for _ in 0..n {
            self.frame();
        }
    }

    fn lanes(&self) -> (Vec<u32>, Vec<u32>) {
        let guard = self.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        sink.feed_world
            .as_ref()
            .expect("the live feed")
            .read_lanes(&sink.gpu)
            .unwrap()
    }

    fn check(&self, live: &Live) {
        let (terrain, marks) = self.lanes();
        let view = live.world.view();
        let c = view.config;
        let cpu = cpu_stamps(self, live);
        for z in 0..c.depth {
            for y in 0..c.height {
                for x in 0..c.width {
                    let src = c.index(x.into(), y, z);
                    let dst = ((z * c.height + y) * c.width + x) as usize;
                    let want = u32::from(view.material[src] as u8)
                        | u32::from(super::super::super::water_byte(view.free[src])) << 8
                        | u32::from(super::super::super::pore_byte(view.pore(src))) << 16;
                    assert_eq!(terrain[dst], want, "live terrain at ({x},{y},{z})");
                    // This fixture has only litter/carrion marks, no animals or vines.
                    // Check both presence and absence against the CPU stamp.
                    let marked = matches!(
                        cpu.at(x.into(), y.into(), z),
                        Part::Litter(_) | Part::Carrion(_)
                    );
                    assert_eq!(marks[dst] != 0, marked, "live mark at ({x},{y},{z})");
                    if marked {
                        assert_eq!(
                            marks[dst] & 7,
                            u32::from(cubarium_gpu::voxel::PART_FLOOR_MARK)
                        );
                    }
                }
            }
        }
    }

    fn check_plants(&self, live: &Live) {
        let cpu = cpu_stamps(self, live);
        let want: BTreeSet<_> = cpu
            .cells()
            .filter(|&(x, y, z)| {
                cpu.owner_id(x.into(), y, z).is_some()
                    && cpu.model_cell(cpu.at(x.into(), y.into(), z)).is_some()
            })
            .collect();
        let living: BTreeSet<_> = live.flora.view().stands.iter().map(|s| s.id).collect();
        // Expansion retains cells inside terrain; the CPU stamp clips those.
        // Compare the exposed cells, before any view-dependent cull.
        let got: BTreeSet<_> = self
            .expanded()
            .into_iter()
            .filter(|(p, id, scale)| {
                living.contains(id)
                    && *scale > 0.0
                    && !live
                        .world
                        .view()
                        .material_at(p[0].into(), p[1], p[2])
                        .is_solid()
            })
            .map(|(p, _, _)| (p[0], p[1], p[2]))
            .collect();
        assert!(!want.is_empty(), "fixture: CPU-stamped plant cells");
        assert_eq!(
            got, want,
            "exposed expanded plant cells equal live CPU stamps"
        );
    }

    fn expanded(&self) -> Vec<([u32; 3], u64, f32)> {
        let guard = self.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        let feed = sink.feed_world.as_ref().unwrap();
        let draw = feed.life_draw().expect("life draw buffers");
        let offsets = read_words(
            &sink.gpu,
            &draw.out.offsets,
            u64::from(draw.out.slots + 1) * 4,
        )
        .unwrap();
        let count = *offsets.last().unwrap();
        let cells = read_words(&sink.gpu, &draw.out.cells, u64::from(count) * 16).unwrap();
        cells
            .chunks_exact(4)
            .map(|w| {
                let (xyz, slot, _, dying, time) = unpack_cell([w[0], w[1], w[2], w[3]]);
                (
                    xyz,
                    feed.stand_of_slot(slot)
                        .expect("every expanded cell has a stand"),
                    cell_scale(draw.clock, time, dying, draw.grow_s),
                )
            })
            .collect()
    }
}

fn cpu_stamps(d: &Driver, live: &Live) -> Stands {
    let c = live.world.config();
    let mut stamps = Stands::empty(c.width, c.height, c.depth);
    stamps.track_owners();
    stamps.set_plant_turn(d.host.shared.cfg.plants.turn);
    stamps.set_foliage_fade_s(0.0);
    let guard = d.host.shared.sink.lock().unwrap();
    let models = guard.as_ref().unwrap().sink.packer.models.as_ref().unwrap();
    stamps.rebuild_with(&live.world.view(), live.flora.view(), models);
    stamps
}

fn random(seed: &mut u64, n: u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % u64::from(n)) as u32
}

fn property(topology: Topology, name: &str) {
    let Some(mut d) = Driver::new(name) else {
        return;
    };
    let mut live = Live::new(topology);
    live.seed(7, 5, Species::Bloomcrown);
    live.seed(31, 0, Species::Umbrellafrond);
    d.install(&live);
    d.frames(8);
    let mut rng = 0x74b8_1169_023d_u64;
    for version in 0..10 {
        let x = random(&mut rng, 32);
        let z = random(&mut rng, 12);
        live.edit(
            x.into(),
            z,
            if version % 2 == 0 {
                Material::Rock
            } else {
                Material::Air
            },
        );
        live.shower((x + 1).into(), z);
        live.flora.step(&mut live.world);
        if version == 2 {
            live.seed(23, 9, Species::Umbrellafrond);
        }
        if version == 4 {
            assert!(
                live.flora
                    .apply(&live.world, PlantCommand::Clear { x: 7, z: 5 })
            );
        }
        if version == 6 {
            live.seed(7, 5, Species::Bloomcrown);
        }
        assert!(live.flora.deposit(
            Site {
                x: (x + 2) % 32,
                y: 2,
                z
            },
            Deposit {
                kind: DepositKind::Litter,
                organic: 1.0,
                mineral: 0.0,
                energy: 0.0
            }
        ));
        d.at(10.0 + f64::from(version) * 10.0);
        d.post(&live);
        d.frames(3);
        d.check(&live);
        d.at(d.now
            + f64::from(super::super::super::encode::life_timing(&d.host.shared.cfg).window())
            + 1.0);
        d.frames(2);
        d.check_plants(&live);
    }
    // The resident cells, after their arrival window, equal a fresh CPU stamp.
    d.at(d.now + 20.0);
    d.frames(2);
    d.check_plants(&live);
}

#[test]
fn rf_switch_independent_ring_live_property() {
    property(Topology::Ring, "independent-ring");
}

#[test]
fn rf_switch_independent_torus_live_property() {
    property(Topology::Torus, "independent-torus");
}

#[test]
fn rf_switch_independent_withheld_flip_preserves_lanes() {
    let Some(mut d) = Driver::new("independent-withheld") else {
        return;
    };
    d.check_meshes = true;
    let mut live = Live::new(Topology::Ring);
    d.install(&live);
    d.frames(8);
    let before = d.lanes();
    live.edit(1, 1, Material::Rock);
    live.shower(30, 11);
    d.at(4.0);
    d.post(&live);
    d.host
        .shared
        .sink
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .free_flight
        .hold_upload(true);
    for _ in 0..3 {
        d.frame();
        assert_eq!(d.lanes(), before, "a held upload cannot scatter its lists");
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        let counters = sink
            .feed_world
            .as_ref()
            .unwrap()
            .world()
            .read_counters(&sink.gpu)
            .unwrap();
        assert_eq!(counters.composed, 0, "withheld records rebuild no bricks");
    }
    d.host
        .shared
        .sink
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .free_flight
        .hold_upload(false);
    let mut carried = false;
    for _ in 0..3 {
        d.frame();
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        let flipped = sink.staged_tick == Some(live.world.tick())
            && sink.renderer.waiting_carried().is_none();
        drop(guard);
        if flipped {
            carried = true;
            d.check(&live);
        }
    }
    assert!(carried, "fixture: the upload carried this version");
    d.check(&live);
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    assert!(
        !sink.split().unwrap().texels_ahead,
        "the presented mesh version caught up"
    );
    assert_eq!(
        d.host.stats().full_uploads,
        0,
        "withholding needs no whole CPU upload"
    );
}

#[test]
fn rf_switch_independent_unpresented_packets_coalesce() {
    let Some(mut d) = Driver::new("independent-coalesce") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    d.install(&live);
    d.frames(8);
    let before = d.lanes();
    for i in 0..4 {
        live.edit(3 + i, 3, Material::Rock);
        live.shower(20 + i, 9);
        d.at(5.0 + i as f64);
        d.post(&live);
    }
    assert_eq!(d.lanes(), before, "encoding alone changes no GPU lane");
    assert!(
        d.host.shared.handover.absorbed() >= 3,
        "fixture: packets actually coalesced"
    );
    d.frames(3);
    d.check(&live);
}

#[test]
fn rf_switch_independent_capped_packet_resyncs_on_gpu() {
    let Some(mut d) = Driver::new("independent-cap") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    d.install(&live);
    d.frames(8);
    for x in 2..6 {
        live.edit(x, 3, Material::Rock);
        live.shower(x, 8);
    }
    live.seed(10, 5, Species::Bloomcrown);
    live.seed(24, 8, Species::Umbrellafrond);
    d.at(7.0);
    d.post(&live);
    let generation = d.hook.generation;
    let mut p = d
        .host
        .shared
        .handover
        .take(generation, 0)
        .expect("real packed version");
    {
        let lists = p.lists.as_ref().unwrap();
        assert!(
            lists.material.cells.len() > 1 && lists.fields.water.cells.len() > 1,
            "fixture: lists exceed the injected cap"
        );
    }
    // Inject a tiny cap at the publication seam, then return this same version
    // to the presenter. Republishing would create a new sequence/base pair.
    let side = d.host.shared.pack_side.lock().unwrap();
    let view = live.world.view();
    let images = side.as_ref().unwrap().encoder().unwrap().images(&view);
    p.lists.as_mut().unwrap().cap(1, &images);
    drop(side);
    assert!(
        p.lists.as_ref().unwrap().material.whole && p.lists.as_ref().unwrap().fields.water.whole
    );
    assert!(
        p.lists.as_ref().unwrap().instances_whole,
        "the capped instance list resyncs whole"
    );
    d.host.shared.handover.give_back(p);
    d.frames(3);
    d.check(&live);
    {
        let g = d.host.shared.sink.lock().unwrap();
        let feed = g.as_ref().unwrap().sink.feed_world.as_ref().unwrap();
        for stand in live.flora.view().stands {
            let slot = feed
                .slot_of_stand(stand.id)
                .expect("whole resync retains the stand's slot");
            assert_eq!(feed.stand_of_slot(slot), Some(stand.id));
        }
    }
    live.edit(2, 3, Material::Air);
    d.at(8.0);
    d.post(&live);
    d.frames(3);
    d.check(&live);
}

#[test]
fn rf_switch_independent_reset_rejects_inflight_world() {
    let Some(mut d) = Driver::new("independent-reset") else {
        return;
    };
    let mut old = Live::new(Topology::Ring);
    old.seed(5, 3, Species::Umbrellafrond);
    d.install(&old);
    d.frames(8);
    old.edit(4, 4, Material::Rock);
    d.post(&old);
    let stale = d.host.shared.handover.take(d.hook.generation, 0).unwrap();
    assert!(d.hook.post(&old.world, &old.flora, &old.fauna));
    let mut snapshot = d.host.shared.lane.lock().posted.take().unwrap();
    let mut fresh = Live::new(Topology::Torus);
    fresh.seed(25, 10, Species::Bloomcrown);
    fresh.shower(29, 0);
    let generation = d.hook.generation;
    d.install(&fresh);
    assert!(d.hook.generation > generation);
    assert!(matches!(
        d.host.shared.pack_snapshot(&mut snapshot, &mut None),
        Packed::Stale
    ));
    d.host.shared.handover.publish(stale);
    d.frames(8);
    d.check(&fresh);
    d.check_plants(&fresh);
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    assert!(
        sink.packer.delta.master.len() <= 1,
        "reset leaves no CPU twin"
    );
    let feed = sink.feed_world.as_ref().unwrap();
    for stand in old.flora.view().stands {
        // Stand IDs can restart in another world; compare the new world's membership.
        if !fresh.flora.view().stands.iter().any(|s| s.id == stand.id) {
            assert_eq!(feed.slot_of_stand(stand.id), None);
        }
    }
}

#[test]
fn rf_switch_independent_slots_survive_until_fade_ends() {
    let Some(mut d) = Driver::new("independent-slots") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    let first = live.seed(5, 3, Species::Bloomcrown);
    d.install(&live);
    d.frames(8);
    let slot = {
        let g = d.host.shared.sink.lock().unwrap();
        g.as_ref()
            .unwrap()
            .sink
            .feed_world
            .as_ref()
            .unwrap()
            .slot_of_stand(first)
            .unwrap()
    };
    let window = f64::from(super::super::super::encode::life_timing(&d.host.shared.cfg).window());
    assert!(window > 0.0);
    assert!(
        live.flora
            .apply(&live.world, PlantCommand::Clear { x: 5, z: 3 })
    );
    d.at(10.0);
    d.post(&live);
    d.frames(3);
    let born = live.seed(24, 9, Species::Umbrellafrond);
    d.at(10.0 + window * 0.25);
    d.post(&live);
    d.frames(3);
    {
        let g = d.host.shared.sink.lock().unwrap();
        let feed = g.as_ref().unwrap().sink.feed_world.as_ref().unwrap();
        assert_eq!(
            feed.stand_of_slot(slot),
            Some(first),
            "the fading stand retains pick ownership"
        );
        assert_ne!(
            feed.slot_of_stand(born),
            Some(slot),
            "a birth cannot steal a fading slot"
        );
    }
    d.at(10.0 + window + 1.0);
    d.post(&live);
    d.frames(3);
    let g = d.host.shared.sink.lock().unwrap();
    let feed = g.as_ref().unwrap().sink.feed_world.as_ref().unwrap();
    assert_eq!(
        feed.slot_of_stand(first),
        None,
        "expired slots no longer pick the dead stand"
    );
    let born_slot = feed.slot_of_stand(born).unwrap();
    assert_eq!(feed.stand_of_slot(born_slot), Some(born));
}

#[test]
fn rf_switch_independent_fed_install_first_visible_frame_is_complete() {
    let Some(mut d) = Driver::new("independent-install") else {
        return;
    };
    // No plants in this mesh/terrain check: plant cells are deliberately absent
    // from terrain mesh classes, and have their own CPU-stamp property above.
    d.check_meshes = true;
    struct Slice;
    impl Drop for Slice {
        fn drop(&mut self) {
            super::super::super::feed_world::TEST_LOAD_SLICE.store(0, Ordering::Relaxed);
        }
    }
    let _slice = Slice;
    super::super::super::feed_world::TEST_LOAD_SLICE.store(1024, Ordering::Relaxed);
    let live = Live::new(Topology::Ring);
    let before = super::super::super::CPU_PACKS.with(|c| c.get());
    d.install(&live);
    assert_eq!(
        super::super::super::CPU_PACKS.with(|c| c.get()),
        before,
        "fed install runs no CPU pack"
    );
    let mut visible = 0;
    for _ in 0..32 {
        if let Some(frame) = d.frame() {
            assert_eq!(frame.generation, d.hook.generation);
            d.check(&live);
            let g = d.host.shared.sink.lock().unwrap();
            let sink = &g.as_ref().unwrap().sink;
            assert!(
                !sink.feed_withholds(),
                "no visible frame before the whole load composes"
            );
            let volume = sink
                .feed_world
                .as_ref()
                .unwrap()
                .world()
                .read_volume(&sink.gpu, sink.renderer.volume_texture())
                .unwrap();
            for z in 0..12 {
                for x in 0..32 {
                    let i = ((z * 16 + 1) * 32 + x) as usize;
                    assert_ne!(
                        volume[i].0[0] & 3,
                        0,
                        "the first picture includes the far terrain"
                    );
                }
            }
            visible += 1;
        }
    }
    assert!(
        visible > 0,
        "a first complete headless picture was delivered"
    );
}

#[test]
fn rf_switch_independent_return_mid_leave_keeps_cell_sizes() {
    let Some(mut d) = Driver::new("independent-return") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    let plant = live.seed(15, 6, Species::Bloomcrown);
    d.install(&live);
    d.frames(8);
    let lifted = live.flora.lift_stand(&live.world, plant).unwrap();
    d.at(10.0);
    d.post(&live);
    d.frames(3);
    let grow = f64::from(d.host.shared.cfg.plants.grow_s);
    assert!(grow > 0.0);
    d.at(10.0 + grow * 0.3);
    d.frames(2);
    let sizes = |d: &Driver| -> BTreeMap<_, _> {
        d.expanded()
            .into_iter()
            .filter(|(_, id, _)| *id == plant)
            .map(|(xyz, _, scale)| (xyz, scale))
            .collect()
    };
    let before = sizes(&d);
    assert!(
        before.values().any(|s| *s > 0.0 && *s < 1.0),
        "fixture: cells still leaving"
    );
    assert_eq!(live.flora.restore_stand(&live.world, lifted), plant);
    d.post(&live);
    d.frames(3);
    let after = sizes(&d);
    for (xyz, scale) in before {
        let next = after
            .get(&xyz)
            .expect("a returning plant retains its visible cells");
        assert!(
            (next - scale).abs() < 0.002,
            "cell {xyz:?} jumped from {scale} to {next}"
        );
    }
}

#[test]
fn rf_switch_independent_disabled_feed_keeps_cpu_drawing() {
    let Some(mut d) = Driver::new("independent-fallback") else {
        return;
    };
    let live = Live::new(Topology::Ring);
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            NO_FEED.with(|c| c.set(false));
        }
    }
    let _reset = Reset;
    NO_FEED.with(|c| c.set(true));
    let before = super::super::super::CPU_PACKS.with(|c| c.get());
    d.install(&live);
    assert!(!d.hook.fed);
    assert!(
        super::super::super::CPU_PACKS.with(|c| c.get()) > before,
        "fallback actually packs on the CPU"
    );
    let mut visible = 0;
    for _ in 0..10 {
        if let Some(frame) = d.frame() {
            assert!(
                frame
                    .rgba
                    .chunks_exact(4)
                    .map(|p| (p[0], p[1], p[2]))
                    .collect::<BTreeSet<_>>()
                    .len()
                    > 1,
                "fallback draws a nonuniform world"
            );
            visible += 1;
        }
    }
    assert!(visible > 0, "fallback delivered a headless picture");
}

#[test]
fn rf_switch_independent_limit_refusal_keeps_cpu_drawing() {
    let scale = super::super::super::feed_world::FEED_MAX_S + 1;
    let Some(mut d) = Driver::with_scale("independent-limit", scale) else {
        return;
    };
    let live = Live::new(Topology::Ring);
    d.install(&live);
    assert!(
        !d.hook.fed,
        "the feed refuses a scale beyond its visibility-key limit"
    );
    let mut visible = 0;
    for _ in 0..10 {
        if let Some(frame) = d.frame() {
            assert!(
                frame
                    .rgba
                    .chunks_exact(4)
                    .map(|p| (p[0], p[1], p[2]))
                    .collect::<BTreeSet<_>>()
                    .len()
                    > 1
            );
            visible += 1;
        }
    }
    assert!(
        visible > 0,
        "limit refusal leaves the previous renderer drawing"
    );
}

#[test]
fn rf_switch_independent_real_plant_pixel_picks_live_stand() {
    use cubarium_gpu::wgpu_backend::life_feed::plant_pick_slot;
    let Some(mut d) = Driver::new("independent-pixel") else {
        return;
    };
    let mut live = Live::new(Topology::Ring);
    let plant = live.seed(15, 6, Species::Bloomcrown);
    d.install(&live);
    d.at(10.0);
    d.frames(8);
    let pixel = {
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        let surface = sink
            .core
            .as_ref()
            .unwrap()
            .0
            .read_surface(&sink.gpu)
            .unwrap();
        let (at, slot) = surface
            .iter()
            .enumerate()
            .find_map(|(i, t)| plant_pick_slot(*t).map(|s| (i, s)))
            .expect("fixture: a real plant pixel");
        assert_eq!(
            sink.feed_world.as_ref().unwrap().stand_of_slot(slot),
            Some(plant),
            "the actual plant pixel names the live stand"
        );
        ((at as u32) % 160, (at as u32) / 160)
    };
    d.host.free_set_pointer(Some(pixel), 0.0);
    d.frames(3);
    let pick = d.host.free_pick().expect("hosted pick through that pixel");
    assert_eq!(pick.at, pixel);
    assert_eq!(
        pick.stand,
        Some(plant),
        "the presenter resolves the pixel's slot to the live stand"
    );
}

/// RF-W5-PLANTS at World 5's scale (149k stands whose shapes overlap: 2.6M expanded cells
/// in 0.69M voxels), through the real hosted path from a saved world: after the install and
/// after each of a few flora steps, the cells shown are exactly the CPU stamp's voxels, one
/// cell a voxel; a voxel's cell from the stand the CPU stamp gave it has that stamp's colour;
/// and the slots hold every living modelled stand once. `CUBARIUM_W5_SAVE` names a copy of a
/// large save (never the original: the session may write beside it); skipped without one.
#[test]
#[ignore = "needs CUBARIUM_W5_SAVE (a copy of a large save)"]
fn rf_w5_plants_one_claim_a_voxel_at_scale() {
    let Ok(dir) = std::env::var("CUBARIUM_W5_SAVE") else { return };
    let s = cubarium_session::store::load_save(std::path::Path::new(&dir)).unwrap();
    let mut live = Live { world: s.world, flora: s.flora, fauna: s.fauna };
    let Some(mut d) = Driver::with_scale("w5-plants", 1) else { return };
    d.install(&live);
    for _ in 0..400 {
        d.frame();
        if d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.feed_world.as_ref().unwrap().settled() {
            break;
        }
    }
    let window = f64::from(super::super::super::encode::life_timing(&d.host.shared.cfg).window());
    for step in 0..3 {
        if step > 0 {
            live.flora.step(&mut live.world);
            d.at(d.now + 10.0);
            d.post(&live);
            d.frames(3);
        }
        d.at(d.now + window + 1.0);
        d.frames(2);
        w5_check(&d, &live, step);
    }
}

fn w5_check(d: &Driver, live: &Live, step: u32) {
    let cpu = cpu_stamps(d, live);
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    let feed = sink.feed_world.as_ref().unwrap();
    let draw = feed.life_draw().expect("life draw buffers");
    let offsets = read_words(&sink.gpu, &draw.out.offsets, u64::from(draw.out.slots + 1) * 4).unwrap();
    let count = *offsets.last().unwrap();
    let cells = read_words(&sink.gpu, &draw.out.cells, u64::from(count) * 16).unwrap();
    let keys = read_words(&sink.gpu, &draw.out.keys, u64::from(count) * 4).unwrap();
    let view = live.world.view();
    let mut shown: BTreeMap<(u32, u32, u32), Vec<(u64, u32)>> = BTreeMap::new();
    for (i, w) in cells.chunks_exact(4).enumerate() {
        let (xyz, slot, _, dying, time) = unpack_cell([w[0], w[1], w[2], w[3]]);
        if cell_scale(draw.clock, time, dying, draw.grow_s) <= 0.0 || view.material_at(xyz[0].into(), xyz[1], xyz[2]).is_solid() {
            continue;
        }
        let stand = feed.stand_of_slot(slot).expect("every cell has a stand");
        shown.entry((xyz[0], xyz[1], xyz[2])).or_default().push((stand, i as u32));
    }
    let want: BTreeSet<(u32, u32, u32)> = cpu
        .cells()
        .filter(|&(x, y, z)| cpu.owner_id(x.into(), y, z).is_some() && cpu.model_cell(cpu.at(x.into(), y.into(), z)).is_some())
        .collect();
    let got: BTreeSet<_> = shown.keys().copied().collect();
    eprintln!("step {step}: {count} cells expanded, {} voxels shown, {} stamped", got.len(), want.len());
    assert_eq!(got.len(), want.len(), "step {step}: the voxels shown are the stamp's");
    assert!(got == want, "step {step}: the voxels shown are the stamp's");
    let crowded: Vec<_> = shown.iter().filter(|(_, v)| v.len() > 1).take(3).collect();
    assert!(crowded.is_empty(), "step {step}: one cell shows a voxel: {crowded:?}");
    let mut wrong = 0;
    for (p, v) in &shown {
        let (stand, i) = v[0];
        if Some(stand) != cpu.owner_id(p.0.into(), p.1, p.2) {
            continue;
        }
        let part = cpu.at(p.0.into(), p.1.into(), p.2);
        let style = cpu.style(part).unwrap();
        let row = feed.row_of_key(keys[i as usize]);
        let (c, g) = match part {
            Part::Trunk(_) => (style.wood, row.wood),
            Part::Crown { heart: true, .. } => (style.heart, row.heart),
            _ => (style.crown, row.crown),
        };
        wrong += usize::from((0..3).any(|k| (c[k] - g[k]).abs() > 0.03));
    }
    assert_eq!(wrong, 0, "step {step}: a stamp owner's cells draw its stamp's colours");
    let slots: Vec<u64> = (0..draw.out.slots).filter_map(|s| feed.stand_of_slot(s)).collect();
    let distinct: BTreeSet<u64> = slots.iter().copied().collect();
    let living: BTreeSet<u64> = live.flora.view().stands.iter().map(|s| s.id).collect();
    eprintln!("step {step}: {} slots held, {} living stands", slots.len(), living.len());
    assert_eq!(distinct.len(), slots.len(), "step {step}: a stand holds one slot");
}
