//! Independent RF-SWITCH checks. Expectations are live-world lanes and CPU stamps,
//! rather than the encoder's shadow or a saved renderer output.
#![forbid(unsafe_code)]

use super::super::*;
use crate::voxel::stand::{Part, Stands};
use cubarium_gpu::plants::{cell_scale, unpack_cell};
use cubarium_voxel::{Command, Config, Material, World, config::Topology};
use cubarium_voxel_flora::{
    Command as PlantCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species,
};
use std::collections::{BTreeMap, BTreeSet};

// A desktop shell can already select the 5080. Require a test opt-in as well
// as the slot's selector before accepting that adapter in a device fixture.
// labd names every lane other than the 5090 (the 5080, vesper's 3080 Ti,
// wardian's 3070: scripts/lab/labkit/gpuguard.py's GPU fallback and the merge
// checks' --gpu) with CUBARIUM_TEST_GPU_LANE and selects its card as
// "vendor:device!"; the fixture must run on that card.
fn selected_lab_gpu() -> Option<(u32, u32)> {
    let selector = std::env::var("MESA_VK_DEVICE_SELECT");
    if let Ok(lane) = std::env::var("CUBARIUM_TEST_GPU_LANE") {
        let ids = selector
            .as_deref()
            .ok()
            .and_then(|s| s.strip_suffix('!'))
            .and_then(|s| s.split_once(':'))
            .and_then(|(v, d)| Some((u32::from_str_radix(v, 16).ok()?, u32::from_str_radix(d, 16).ok()?)));
        return Some(ids.unwrap_or_else(|| {
            panic!("lab lane {lane}: MESA_VK_DEVICE_SELECT must be vendor:device! (got {selector:?})")
        }));
    }
    (selector.as_deref() == Ok("10de:2b85!")).then_some((0x10de, 0x2b85))
}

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
            soil_hold_deg: 0.0,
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
    host: crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost,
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
            ran: false,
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
        // EDITOR-VANISH: the app posts only from a loop period, which says whether the world
        // ran; this driver posts directly and moves the frame clock itself ([`Driver::at`]) to
        // play a running world's fades, so it posts as a world that ran (a paused world's
        // edits are drawn at once, with no fade to play).
        self.hook.ran = true;
        assert!(
            self.hook.post(&live.world, &live.flora, &live.fauna),
            "a free snapshot slot"
        );
        self.pack_posted();
    }

    /// Return the existing CPU-pack counter's delta from the worker that did the pack.
    fn pack_posted(&self) -> u64 {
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
                    let before = crate::sink::gpu::voxel::CPU_PACKS.with(|c| c.get());
                    let mut packed = self.host.shared.pack_snapshot(&mut snap, &mut None);
                    if matches!(packed, Packed::AwaitingLight) {
                        // The CPU fallback bakes its sky off-thread. Cross that bake's
                        // completion barrier, then retry the same snapshot as pack_main does.
                        assert!(
                            self.host.shared.pack_side.lock().unwrap().as_mut().unwrap()
                                .wait_sky(Duration::from_secs(5)),
                            "the fallback sky bake completed"
                        );
                        packed = self.host.shared.pack_snapshot(&mut snap, &mut None);
                    }
                    assert!(matches!(packed, Packed::Done));
                    self.host.shared.lane.done(snap);
                    crate::sink::gpu::voxel::CPU_PACKS.with(|c| c.get() - before)
                })
                .join()
                .unwrap()
        })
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
        // The presenter polls its read-back ring without blocking, so without this a frame
        // submitted now is handed over only once the GPU happens to finish it: the CPU
        // fallback (no GPU world to read back below) then delivered nothing in ten passes on
        // a loaded GPU. Finish everything submitted; the next pass hands it over.
        if let Some(st) = guard.as_ref() {
            st.sink
                .gpu
                .wait_off_frame(None, Duration::from_secs(30))
                .expect("the submitted frame finishes on the GPU");
        }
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
        draw.out.read(&sink.gpu).unwrap().cells.into_iter()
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
    cpu_stamps_with(d, live, false)
}

/// [`cpu_stamps`], with the dossiers' emissive colours when `emission`.
fn cpu_stamps_with(d: &Driver, live: &Live, emission: bool) -> Stands {
    let c = live.world.config();
    let mut stamps = Stands::empty(c.width, c.height, c.depth);
    stamps.set_emission(emission);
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

/// The CPU fallback still has an encoder, but periods must carry CPU styles and texels.
#[test]
fn hosted_fallback_period_with_encoder_presents() {
    let Some(mut d) = Driver::new("fallback-period") else {
        panic!("fallback period test requires a GPU");
    };
    let mut live = Live::new(Topology::Ring);
    NO_FEED.with(|c| c.set(true));
    d.install(&live);
    NO_FEED.with(|c| c.set(false));
    assert!(!d.hook.fed, "fixture uses the CPU fallback");
    assert!(d.host.shared.pack_side.lock().unwrap().as_ref().unwrap().encoder().is_some());
    {
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        assert!(sink.feed_world.is_none());
        let info = sink.gpu.adapter.get_info();
        eprintln!("FALLBACK-PERIOD GPU: {} ({:04x}:{:04x})", info.name, info.vendor, info.device);
        if let Some(expected) = selected_lab_gpu() {
            assert_eq!((info.vendor, info.device), expected);
        } else {
            assert!(!info.name.contains("5080"), "display GPU requires an explicit lab lane");
        }
    }
    d.frames(10);
    let before = d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.packer.delta.master.clone();
    live.edit(8, 8, Material::Rock);
    d.hook.period(&live.world, &live.flora, &live.fauna, true, Driver::clock(&live));
    d.pack_posted();
    // Run the production presenter directly: before the fix this panics in adopt's
    // style copy, rather than timing out waiting for a crashed presenter thread.
    let mut visible = 0;
    for _ in 0..10 {
        if let Some(frame) = d.frame() {
            assert!(frame.rgba.chunks_exact(4).map(|p| (p[0], p[1], p[2])).collect::<BTreeSet<_>>().len() > 1);
            visible += 1;
        }
    }
    assert!(visible > 0, "the first fallback period delivered a picture");
    let expected = d.host.shared.pack_side.lock().unwrap().as_ref().unwrap().master().to_vec();
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    assert_eq!(sink.staged_tick, Some(live.world.tick()));
    assert!(sink.split().unwrap().lists_staged > 1, "the period was adopted");
    assert_ne!(sink.packer.delta.master, before, "the terrain edit reached the presenter");
    assert_eq!(sink.packer.delta.master, expected, "the presenter holds the CPU pack's texels");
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
/// cell a voxel, each of the stand the CPU stamp gave it (RF-CLAIM-ORDER) in that stamp's colour;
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
    let cpu = cpu_stamps_with(d, live, true);
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    let feed = sink.feed_world.as_ref().unwrap();
    let draw = feed.life_draw().expect("life draw buffers");
    let read = draw.out.read(&sink.gpu).unwrap();
    let count = read.cells.len() as u32;
    let cells: &[u32] = bytemuck::cast_slice(&read.cells);
    let keys = &read.keys;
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
    // RF-CLAIM-ORDER: the stand shown in a voxel is the stamp's owner there, and draws its
    // stamp's colours. Where the owner's own expansion has no cell in the voxel at all, the
    // claim had nothing to pick: counted apart (`absent`), as the shape's difference it is.
    let mut claimants: BTreeMap<(u32, u32, u32), BTreeSet<u64>> = BTreeMap::new();
    for w in cells.chunks_exact(4) {
        let (xyz, slot, ..) = unpack_cell([w[0], w[1], w[2], w[3]]);
        if let Some(stand) = feed.stand_of_slot(slot) {
            claimants.entry((xyz[0], xyz[1], xyz[2])).or_default().insert(stand);
        }
    }
    let of = |id: u64| live.flora.view().stands.iter().find(|s| s.id == id).map(|s| (s.id, s.site, s.place, s.species, s.foliage));
    let (mut wrong, mut differ, mut absent) = (0, 0, 0);
    let (mut lit_cpu, mut lit_gpu, mut emit_wrong) = (0, 0, 0);
    // RF-W5-COLOUR: what the plant pass shades for each cell: its visibility sample read back
    // by the pass's own words, coloured through the table as the pass binds it.
    let probe = cubarium_gpu::wgpu_backend::life_feed::probe_shown_cells(&sink.gpu, &draw, count).unwrap();
    let (mut shade_cell, mut shade_wrong, mut shade_emit) = (0, 0, 0);
    // RF-OUTLINE: each shown crown voxel's edge bits (bit 0 open toward -x, bit 1 toward +x)
    // against the CPU encoder's (`encode.rs`: `plant_glyph` of `Stands::crown_continues` over
    // the whole stamp), in the plant pass's cell word and in the bin entry the volume takes.
    // A crown beside an `absent` voxel (the owner's shape has no cell there: another stand
    // shows) is counted apart: its neighbour differs from the stamp, not its rule.
    let (mut crowns, mut edge_cell, mut edge_bin, mut edge_absent) = (0, 0, 0, 0);
    let mut edge_checks = Vec::new();
    let mut absent_at = BTreeSet::new();
    let bin_glyph: BTreeMap<u32, u32> = {
        read.bin_cells.iter().map(|e| (e[2], (e[1] >> 3) & 3)).collect()
    };
    for (p, v) in &shown {
        let (stand, i) = v[0];
        let owner = cpu.owner_id(p.0.into(), p.1, p.2);
        if Some(stand) != owner {
            let claimed = owner.is_some_and(|o| claimants.get(p).is_some_and(|c| c.contains(&o)));
            if claimed {
                differ += 1;
            } else {
                absent += 1;
                absent_at.insert(*p);
            }
            if differ + absent <= 4 {
                eprintln!(
                    "step {step}: {p:?} shows {:?}, the stamp {:?} (part {:?}); the owner has a cell here: {claimed}",
                    of(stand),
                    owner.and_then(of),
                    cpu.at(p.0.into(), p.1.into(), p.2)
                );
            }
            continue;
        }
        let part = cpu.at(p.0.into(), p.1.into(), p.2);
        if matches!(part, Part::Crown { .. }) {
            let x = i64::from(p.0);
            let want = u32::from(
                crate::voxel::appearance::plant_glyph(
                    part,
                    !cpu.crown_continues(part, x - 1, p.1, p.2),
                    !cpu.crown_continues(part, x + 1, p.1, p.2),
                )
                .0,
            ) & 3;
            let got = (cells[i as usize * 4 + 3] >> 27) & 3;
            let bin = bin_glyph.get(&i).copied();
            edge_checks.push((*p, got, bin, want));
        }
        let style = cpu.style(part).unwrap();
        let row = feed.row_of_key(keys[i as usize]);
        let (c, g) = match part {
            Part::Trunk(_) => (style.wood, row.wood),
            Part::Crown { heart: true, .. } => (style.heart, row.heart),
            _ => (style.crown, row.crown),
        };
        wrong += usize::from((0..3).any(|k| (c[k] - g[k]).abs() > 0.03));
        // The emissive colour, where the feed lights emission (`[light] emission`).
        let e = cpu.emission(part).unwrap_or([0.0; 3]);
        lit_cpu += usize::from(e != [0.0; 3]);
        lit_gpu += usize::from(row.emit[..3] != [0.0; 3]);
        emit_wrong += usize::from((0..3).any(|k| (e[k] - row.emit[k]).abs() > 0.03));
        let pr = probe[i as usize];
        shade_cell += usize::from(pr.cell != Some(i));
        shade_wrong += usize::from((0..3).any(|k| (c[k] - pr.colour[k]).abs() > 0.03));
        shade_emit += usize::from((0..3).any(|k| (e[k] - pr.emit[k]).abs() > 0.03));
    }
    eprintln!(
        "step {step}: of {} voxels, {differ} show another stand than the stamp's owner though it has a cell there, \
         {absent} lack a cell of the owner, {wrong} draw another colour than the stamp's; \
         emissive: {lit_cpu} on the stamp, {lit_gpu} on the feed, {emit_wrong} differ",
        shown.len()
    );
    eprintln!(
        "step {step}: the plant pass shades {shade_cell} of them as another cell, {shade_wrong} in another colour than the stamp's, \
         {shade_emit} with another emission"
    );
    let width = live.world.config().width;
    for (p, got, bin, want) in edge_checks {
        let beside = [(p.0 + width - 1) % width, (p.0 + 1) % width];
        if beside.iter().any(|&x| absent_at.contains(&(x, p.1, p.2))) {
            edge_absent += 1;
            continue;
        }
        crowns += 1;
        edge_cell += usize::from(got != want);
        edge_bin += usize::from(bin != Some(want));
        if got != want && edge_cell <= 3 {
            eprintln!("step {step}: crown {p:?} edges {got:#04b}, the encoder's {want:#04b}");
        }
    }
    eprintln!(
        "step {step}: of {crowns} shown crown voxels, {edge_cell} draw other edges than the encoder's in the plant pass, \
         {edge_bin} in the volume's bin entry ({edge_absent} beside an absent voxel not counted)"
    );
    // RF-GLOW: the glow's sources per glow cell, as `record_glow` added them on the GPU (less
    // the host's mark emitters), against main's (`voxel.rs` glow emitters): every stamped
    // emitting voxel of a modelled stand, its stamp emission times the glow gain times its
    // owner's candle curve gain. Each emitting expanded cell is also sorted by kind: drawn (the
    // plant pass shows it), lost (a claim loser or a gone cell: drawn at size 0) or buried.
    let life = feed.life();
    let sources = life.read_glow_sources(&sink.gpu).unwrap();
    let (gain, grid, marks) = life.glow_marks();
    let gains = sink.renderer.emit_gains();
    let candle = crate::voxel::candle::Candle::of(&d.host.shared.cfg.light);
    let cell_of = |x: u32, y: u32, z: u32| {
        let g = cubarium_gpu::voxel::GLOW_CELL;
        ((z / g * grid.1 + y / g) * grid.0 + x / g) as usize
    };
    let mut gpu_glow = sources;
    for ([x, y, z], rgb) in &marks {
        let c = cell_of(*x, *y, *z);
        if c < gpu_glow.len() {
            for k in 0..3 {
                gpu_glow[c][k] -= (rgb[k] * gain).max(0.0);
            }
        }
    }
    let mut cpu_glow = vec![[0.0f32; 3]; gpu_glow.len()];
    for (x, y, z) in cpu.cells() {
        let Some(owner) = cpu.owner_id(x.into(), y, z) else { continue };
        let part = cpu.at(x.into(), y.into(), z);
        let Some((species, _)) = cpu.model_cell(part) else { continue };
        let Some(e) = cpu.emission(part) else { continue };
        let curve = if candle.on() && species == Species::Glowcap { candle.class_of(owner) } else { 0 };
        let g = gain * gains.get(usize::from(curve)).copied().unwrap_or(1.0);
        let c = cell_of(x, y, z);
        for k in 0..3 {
            cpu_glow[c][k] += (e[k] * g).max(0.0);
        }
    }
    let (mut glow_cells, mut glow_differ, mut glow_more) = (0, 0, [0.0f64; 3]);
    for (a, b) in gpu_glow.iter().zip(&cpu_glow) {
        glow_cells += usize::from(a.iter().chain(b).any(|&v| v.abs() > 1e-4));
        let off = (0..3).any(|k| (a[k] - b[k]).abs() > 2e-3 + 1e-4 * b[k].abs());
        glow_differ += usize::from(off);
        for k in 0..3 {
            glow_more[k] += f64::from(a[k] - b[k]);
        }
    }
    let mut kinds: BTreeMap<&str, (usize, BTreeSet<(u32, u32, u32)>)> = BTreeMap::new();
    for (i, w) in cells.chunks_exact(4).enumerate() {
        let (xyz, _, _, dying, time) = unpack_cell([w[0], w[1], w[2], w[3]]);
        if feed.row_of_key(keys[i]).emit[..3].iter().all(|&v| v <= 0.0) {
            continue;
        }
        let kind = if view.material_at(xyz[0].into(), xyz[1], xyz[2]).is_solid() {
            "buried"
        } else if cell_scale(draw.clock, time, dying, draw.grow_s) > 0.0 {
            "drawn"
        } else {
            "lost"
        };
        let k = kinds.entry(kind).or_default();
        k.0 += 1;
        k.1.insert((xyz[0], xyz[1], xyz[2]));
    }
    let kinds: Vec<_> = kinds.iter().map(|(k, (n, v))| format!("{k} {n} cells in {} voxels", v.len())).collect();
    eprintln!(
        "step {step}: glow sources: {glow_differ} of {glow_cells} lit glow cells differ from main's; the feed's sum less main's \
         {glow_more:.2?}; emitting cells: {}",
        kinds.join(", ")
    );
    assert_eq!(differ, 0, "step {step}: each voxel shows the stamp's owner");
    assert_eq!(shade_cell, 0, "step {step}: the plant pass shades each shown cell as itself");
    assert_eq!(shade_wrong, 0, "step {step}: the plant pass shades each voxel in its stamp's colour");
    assert_eq!(shade_emit, 0, "step {step}: the plant pass shades each voxel with its stamp's emission");
    assert_eq!(wrong, 0, "step {step}: a stamp owner's cells draw its stamp's colours");
    assert_eq!(emit_wrong, 0, "step {step}: a stamp owner's cells emit its stamp's emissive colour");
    assert_eq!(edge_cell, 0, "step {step}: each crown voxel's edges are the encoder's (plant pass)");
    assert_eq!(edge_bin, 0, "step {step}: each crown voxel's edges are the encoder's (volume)");
    let slots: Vec<u64> = (0..draw.out.slots).filter_map(|s| feed.stand_of_slot(s)).collect();
    let distinct: BTreeSet<u64> = slots.iter().copied().collect();
    let living: BTreeSet<u64> = live.flora.view().stands.iter().map(|s| s.id).collect();
    eprintln!("step {step}: {} slots held, {} living stands", slots.len(), living.len());
    assert_eq!(distinct.len(), slots.len(), "step {step}: a stand holds one slot");
    assert_eq!(glow_differ, 0, "step {step}: the glow's sources are main's, glow cell by glow cell");
}

/// RF-CLAIM-ORDER, a measurement rather than a check: in each of `hosted_capture`'s four
/// World 5 shots (its `scenes` and `shots`, 1280 x 720, framed here the same way), the plant
/// voxels the feed shows, split by whether today's app draws them (the first
/// `MAX_PLANT_CELLS` trunk and crown voxels in grid order, `PlantTracker::gather`) or not
/// (past that cap: drawn only by the feed). A ray a pixel (every second pixel each way) is
/// marched through the stamp until it meets solid ground or a plant voxel (from its first air:
/// the cave shot's eye is in rock). Prints; asserts only that the shots see plants.
#[test]
#[ignore = "needs CUBARIUM_W5_SAVE (a copy of a large save)"]
fn rf_w5_plants_in_list_and_past_the_cap_by_view() {
    use cubarium_gpu::wgpu_backend::render_core::camera::CoreCamera;
    let Ok(dir) = std::env::var("CUBARIUM_W5_SAVE") else { return };
    let s = cubarium_session::store::load_save(std::path::Path::new(&dir)).unwrap();
    let live = Live { world: s.world, flora: s.flora, fauna: s.fauna };
    let Some(mut d) = Driver::with_scale("w5-census", 1) else { return };
    d.install(&live);
    for _ in 0..400 {
        d.frame();
        if d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.feed_world.as_ref().unwrap().settled() {
            break;
        }
    }
    let cpu = cpu_stamps(&d, &live);
    // Each voxel's claimants on the feed (stand, slot, part), for the claim 0b769665 drew
    // (the lowest (crown, slot)): how many on-screen voxels it showed another stand in.
    let mut claims: BTreeMap<(u32, u32, u32), Vec<(u64, u32, u32)>> = BTreeMap::new();
    {
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        let feed = sink.feed_world.as_ref().unwrap();
        let draw = feed.life_draw().expect("life draw buffers");
        for w in draw.out.read(&sink.gpu).unwrap().cells {
            let (xyz, slot, ..) = unpack_cell([w[0], w[1], w[2], w[3]]);
            if let Some(stand) = feed.stand_of_slot(slot) {
                claims.entry((xyz[0], xyz[1], xyz[2])).or_default().push((stand, slot, (w[3] >> 24) & 7));
            }
        }
    }
    let view = live.world.view();
    let c = live.world.config();
    let (w, h, dep) = (c.width, c.height, c.depth);
    let index = |x: u32, y: u32, z: u32| (u64::from(z) * u64::from(w) + u64::from(x)) * u64::from(h) + u64::from(y);
    // Today's list: trunk and crown voxels in grid order, cut at the cap.
    let mut plants: Vec<u64> = cpu
        .cells()
        .filter(|&(x, y, z)| matches!(cpu.at(x.into(), y.into(), z), Part::Trunk(_) | Part::Crown { .. }))
        .map(|(x, y, z)| index(x, y, z))
        .collect();
    plants.sort_unstable();
    let cap = cubarium_gpu::plants::MAX_PLANT_CELLS;
    let cut = plants.get(cap).copied().unwrap_or(u64::MAX);
    eprintln!("{} trunk and crown voxels; today's list draws the first {cap} (grid index < {cut})", plants.len());
    // hosted_capture's `scenes`: the 32 x 32 column cell with the most stands (not glowcaps),
    // and the one with the most roofed glowcaps; the mean site of each.
    let mut cells: BTreeMap<(u32, u32, bool), (u32, [f64; 3])> = BTreeMap::new();
    for st in live.flora.view().stands {
        let site = st.site;
        let cave = st.species == Species::Glowcap;
        if cave && view.surface_y(i64::from(site.x), site.z).is_none_or(|top| top < site.y + 3) {
            continue;
        }
        let e = cells.entry((site.x / 32, site.z / 32, cave)).or_default();
        e.0 += 1;
        for (acc, v) in e.1.iter_mut().zip([site.x, site.y, site.z]) {
            *acc += f64::from(v);
        }
    }
    let best = |cave: bool| {
        cells.iter().filter(|((.., c), _)| *c == cave).max_by_key(|(_, (n, _))| *n).map(|(_, (n, sum))| {
            let m = sum.map(|v| v / f64::from(*n));
            [(m[0] as f32 + 0.5).min(w as f32), m[1] as f32 + 2.0, (m[2] as f32 + 0.5).min(dep as f32)]
        })
    };
    let (wf, hf, df) = (w as f32, h as f32, dep as f32);
    let centre = [wf * 0.5, hf * 0.25, df * 0.5];
    let forest = best(false).unwrap_or([centre[0], hf * 0.5, centre[2]]);
    let cave = best(true).unwrap_or(forest);
    let size = (1280u32, 720u32);
    let shots = [
        ("near", CoreCamera::orthographic(forest, 30.0, 35.0, wf.min(df).clamp(24.0, 96.0) * 720.0 / 1280.0)),
        ("far", CoreCamera::orthographic(centre, 30.0, 35.0, wf.max(df) * 1.25 * 720.0 / 1280.0)),
        ("low", CoreCamera::framing(forest, 30.0, 10.0, crate::sink::gpu::voxel::hosted::free_cam::FOV_Y_DEG, wf.min(df).clamp(24.0, 64.0), size)),
        ("cave", CoreCamera::framing(cave, 30.0, 15.0, crate::sink::gpu::voxel::hosted::free_cam::FOV_Y_DEG, 32.0, size)),
    ];
    let plant: BTreeSet<u64> = plants.iter().copied().collect();
    let wraps_z = c.topology.wraps_z();
    for (name, cam) in shots {
        let v = cam.view(size);
        let (mut px_in, mut px_past, mut px) = (0u64, 0u64, 0u64);
        let (mut vox_in, mut vox_past) = (BTreeSet::new(), BTreeSet::new());
        let mut seen: BTreeSet<(u32, u32, u32)> = BTreeSet::new();
        for qy in (0..size.1).step_by(2) {
            for qx in (0..size.0).step_by(2) {
                px += 1;
                let (o, dirn) = v.rays.at([qx as f32 + 0.5, qy as f32 + 0.5]);
                // Amanatides-Woo through the grid; x wraps, z wraps on a torus.
                let o = o.map(f64::from);
                let dv = dirn.map(f64::from);
                let mut cell = o.map(|a| a.floor() as i64);
                let step = dv.map(|a| if a > 0.0 { 1i64 } else { -1 });
                let mut tmax = [0.0f64; 3];
                let mut tdelta = [0.0f64; 3];
                for k in 0..3 {
                    tdelta[k] = if dv[k] == 0.0 { f64::INFINITY } else { (1.0 / dv[k]).abs() };
                    let next = if dv[k] > 0.0 { cell[k] as f64 + 1.0 } else { cell[k] as f64 };
                    tmax[k] = if dv[k] == 0.0 { f64::INFINITY } else { (next - o[k]) / dv[k] };
                }
                let reach = f64::from(v.rays.reach);
                // An eye inside rock sees from the first air on (the cave shot's eye is).
                let mut aired = false;
                loop {
                    let k = (0..3).min_by(|&a, &b| tmax[a].total_cmp(&tmax[b])).unwrap();
                    if tmax[k] > reach {
                        break;
                    }
                    cell[k] += step[k];
                    tmax[k] += tdelta[k];
                    let y = cell[1];
                    if (y < 0 && step[1] < 0) || (y >= i64::from(h) && step[1] > 0) {
                        break;
                    }
                    if y < 0 || y >= i64::from(h) {
                        continue;
                    }
                    let x = cell[0].rem_euclid(i64::from(w)) as u32;
                    let z = if wraps_z {
                        cell[2].rem_euclid(i64::from(dep)) as u32
                    } else if (0..i64::from(dep)).contains(&cell[2]) {
                        cell[2] as u32
                    } else {
                        continue;
                    };
                    let y = y as u32;
                    if view.material_at(x.into(), y, z).is_solid() {
                        if aired {
                            break;
                        }
                        continue;
                    }
                    aired = true;
                    let i = index(x, y, z);
                    if plant.contains(&i) {
                        seen.insert((x, y, z));
                        if i < cut {
                            px_in += 1;
                            vox_in.insert(i);
                        } else {
                            px_past += 1;
                            vox_past.insert(i);
                        }
                        break;
                    }
                }
            }
        }
        let shared = seen.iter().filter(|p| claims.get(p).is_some_and(|c| c.len() > 1)).count();
        let old_rule = seen
            .iter()
            .filter(|p| {
                let owner = cpu.owner_id(p.0.into(), p.1, p.2);
                let old = claims.get(p).and_then(|c| c.iter().min_by_key(|c| (c.2 != 1, c.1))).map(|c| c.0);
                old.is_some() && old != owner
            })
            .count();
        eprintln!(
            "{name}: plant voxels on screen {} in today's list, {} past its cap; pixels (1 in 4 sampled) {px_in} in, {px_past} past, of {px}; \
             {shared} of them held by 2+ stands, {old_rule} shown by another stand than the stamp's under 0b769665's lower-slot claim",
            vox_in.len(),
            vox_past.len()
        );
        assert!(px_in + px_past > 0, "{name}: the shot sees plants");
    }
}

#[path = "animal_pick_independent.rs"]
mod animal_pick_independent;

#[path = "fallback_period_independent.rs"]
mod fallback_period_independent;

#[path = "hosted_vanish_round3.rs"]
mod vanish_round3;
