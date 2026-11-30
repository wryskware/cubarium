//! WATER-CPU-TESTS, the independent pass on the GPU water's lighter CPU side, on a device.
//! They run with `CUBARIUM_WATER_GPU_TESTS=1` (and `CUBARIUM_GPU` naming the card under an
//! agent) and skip without it.
//!
//! - **The reader sees the tick's start**: a reader handed the world between submission and
//!   the join gets the world as it stood when the tick began, to the byte of its save and its
//!   wet set, through a dam removed, a downpour, unrepresentable pours, plant withdrawals and
//!   a dig between ticks; the books close and the mirror is the device's after every tick.
//! - **One world whatever the threads**: the scatter's bands and the room calculation's pool
//!   leave the same save at 1, 2, 3 and 8 threads, and a delta list too small for the tick (the
//!   whole field read back, infiltration settled from the receipts) leaves it too.
//! - **The discharge checkpoints**: after ticks nobody read, the world's faces are a dense
//!   readback's; dropping the device with the last checkpoint unread loses none of it, and a
//!   CPU tick after either is the same.
//!
//! Oracles: a save taken before the step; a dense readback of the device (`read_q`,
//! `read_free`); the same run at another thread count or delta capacity; conservation (the
//! ledger's residual). No number of the fixture is pinned.

use cubarium_voxel::{Command, Config, Material, Pipes, Topology, World, water};
use cubarium_water_gpu::leg::GpuLeg;
use cubarium_water_gpu::{ONE, Options, Tick};

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

fn books(w: &World, what: &str) {
    let v = w.view();
    let r = v.total_residual();
    assert!(r.abs() <= 1e-9 * v.total_water_m3().max(1.0), "{what}: residual {r} m³ of {} m³", v.total_water_m3());
}

fn mirror_is_device(leg: &GpuLeg, w: &World, what: &str) {
    let dev = leg.water().expect("a device state").read_free(leg.gpu()).expect("read back");
    for (i, (&d, &f)) in dev.iter().zip(w.view().free.iter()).enumerate() {
        let u = (f * f64::from(ONE)).round() as u32;
        assert_eq!(d, u, "{what}: cell {i}: device {d} units, mirror {f}");
    }
}

fn wet_set(w: &World) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    w.view().wet_cells(&mut out).then(|| {
        out.sort_unstable();
        out
    })
}

const W: u32 = 64;
const D: u32 = 8;
const H: u32 = 16;
const DAM_X: i64 = 20;

/// An empty world with no weather but a downpour of 5 cm/s over every open column (the open
/// budget), no groundwater and no film, the pipes on.
fn reservoir_config(width: u32, depth: u32, height: u32) -> World {
    weather_config(width, depth, height, 0.05)
}

fn weather_config(width: u32, depth: u32, height: u32, rain_m_per_s: f64) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        seed: 41,
        topology: Topology::Torus,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        pipes: Pipes { enabled: true, ..Pipes::default() },
        ..Config::default()
    })
}

/// 64 × 8 columns (512: the pooled scatter's threshold), a bedrock floor, soil over the
/// right half, a reservoir held by walls at `x = 0` and a dam at `x = 20`, and a downpour of
/// 5 cm/s over every open column (the open budget).
fn reservoir() -> World {
    let mut w = reservoir_config(W, D, H);
    let set = |w: &mut World, x: i64, y: u32, z: u32, material: Material| {
        w.apply(Command::SetMaterial { x, y, z, material });
    };
    for z in 0..D {
        for x in 0..i64::from(W) {
            set(&mut w, x, 0, z, Material::Bedrock);
            if x >= 32 {
                set(&mut w, x, 1, z, Material::Soil);
            }
        }
        for y in 1..H - 1 {
            set(&mut w, 0, y, z, Material::Bedrock);
            set(&mut w, DAM_X, y, z, Material::Bedrock);
        }
        for x in 1..DAM_X {
            for y in 1..12 {
                let got = w.apply(Command::AddWater { x, y, z, volume_m3: 1.0 });
                assert!((got - 1.0).abs() < 1e-9, "fixture refused water");
            }
        }
    }
    w
}

/// The CPU's writes between ticks: the dam removed after tick 1, a third of a cell (no whole
/// number of units) poured from high up, plants' withdrawals from the soil, and a dig.
fn edits(w: &mut World, t: u32) {
    if t == 2 {
        for z in 0..D {
            for y in 1..H - 1 {
                w.apply(Command::SetMaterial { x: DAM_X, y, z, material: Material::Air });
            }
        }
    }
    if t % 3 == 1 {
        w.apply(Command::AddWater { x: 40 + i64::from(t), y: H - 2, z: t % D, volume_m3: 1.0 / 3.0 });
    }
    if t == 4 || t == 6 {
        let plane = (W * D) as usize;
        let cells: Vec<(usize, f64)> = (40..48).map(|x| (plane + 3 * W as usize + x, 0.01)).collect();
        let mut gave = Vec::new();
        w.withdraw_pores(&cells, &mut gave);
    }
    if t == 5 {
        w.apply(Command::SetMaterial { x: 50, y: 1, z: 2, material: Material::Air });
    }
}

/// One GPU tick as the sim's overlapped schedule runs it after its begin (`water::begin`,
/// the caller's), with `reader` between the submission and the join.
fn tick(leg: &mut GpuLeg, w: &mut World, threads: usize, reader: Option<&mut dyn FnMut(&World)>) -> Tick {
    let due = w.water_due();
    let t = leg.step_with(w, threads, reader).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    if due {
        water::slow_phases(w, threads);
    }
    w.advance_tick();
    t
}

#[test]
fn water_lean_the_reader_sees_the_tick_start_and_the_books_close() {
    let Some(mut leg) = device() else { return };
    let mut w = reservoir();
    let mut infiltrated = false;
    for t in 0..10u32 {
        edits(&mut w, t);
        if t == 6 {
            // The device state forgotten: this tick uploads every cell (snapping each fill).
            leg.reset();
        }
        // The tick's start as the sim sees it: after its begin, before the water.
        water::begin(&mut w);
        let start = w.save();
        let start_free = w.view().free.to_vec();
        let start_wet = wet_set(&w);
        let (start_digest, start_ledger) = (w.water_digest(), w.view().ledger.clone());
        let mut reads = 0;
        let mut read = |r: &World| {
            reads += 1;
            if t == 0 {
                // Before the first exchange the discharge field is unsized (every face at
                // rest); the upload sizes it to zeros, the same state in another form, so
                // the bytes differ there. Everything else, and the faces at rest:
                assert_eq!(r.water_digest(), start_digest, "tick 0: the reader's water");
                assert!(r.view().free.iter().zip(&start_free).all(|(a, b)| a.to_bits() == b.to_bits()), "tick 0: the reader's fills");
                assert_eq!(*r.view().ledger, start_ledger, "tick 0: the reader's books");
                assert!(r.pipe_faces().0.iter().chain(r.pipe_faces().1).all(|&q| q == 0.0), "tick 0: faces not at rest");
            } else {
                assert!(r.save() == start, "tick {t}: the reader's world is not the tick's start");
            }
            assert_eq!(wet_set(r), start_wet, "tick {t}: the reader's wet set is not the tick's start");
        };
        let got = tick(&mut leg, &mut w, 4, Some(&mut read));
        assert_eq!(reads, 1, "tick {t}: the reader ran {reads} times");
        assert!(got.overlapped_read, "tick {t}: the reader did not overlap the device");
        infiltrated |= got.infiltration_columns > 0;
        // The water did move this tick (the reader's view is not trivially the end's).
        let moved = start_free.iter().zip(w.view().free.iter()).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
        assert!(moved > 100, "fixture, tick {t}: only {moved} cells changed");
        mirror_is_device(&leg, &w, &format!("tick {t}"));
        books(&w, &format!("tick {t}"));
    }
    assert!(infiltrated, "fixture: the soil took rain");
    assert!(w.view().ledger.rain_in > 0.0, "fixture: it rained");
}

/// `ticks` ticks of `world` with `edit` between them, at `threads`, with the delta list `cap`.
fn run(world: fn() -> World, edit: fn(&mut World, u32), ticks: u32, threads: usize, cap: Option<u32>) -> (Vec<u8>, Vec<Tick>) {
    let mut leg = device().expect("checked by the caller");
    let mut w = world();
    if let Some(cap) = cap {
        let c = w.config();
        let mut o = Options::for_world((c.width * c.depth) as usize, c.height as usize, c.pipes.max_steps);
        o.cap = cap;
        leg.set_options(Some(o));
    }
    let mut out = Vec::new();
    for t in 0..ticks {
        edit(&mut w, t);
        water::begin(&mut w);
        let mut read = |_: &World| {};
        out.push(tick(&mut leg, &mut w, threads, Some(&mut read)));
        books(&w, &format!("{threads} threads, cap {cap:?}, tick {t}"));
    }
    (w.save(), out)
}

#[test]
fn water_lean_every_thread_count_leaves_one_world() {
    if device().is_none() {
        return;
    }
    let (one, ticks) = run(reservoir, edits, 12, 1, None);
    assert!(ticks.iter().any(|t| t.scattered_cells >= 512), "fixture: a tick returned enough cells for the pooled scatter");
    assert!(ticks.iter().any(|t| t.infiltration_columns > 0), "fixture: the soil took water");
    for threads in [2, 3, 8, 3] {
        let (save, _) = run(reservoir, edits, 12, threads, None);
        assert!(save == one, "{threads} threads: the world left the one-thread world");
    }
}

#[test]
fn small_delta_caps_preserve_the_world_across_ticks() {
    if device().is_none() { return; }
    let (expected, _) = run(reservoir, edits, 3, 1, None);
    for cap in [0, 31] {
        let (save, ticks) = run(reservoir, edits, 3, 2, Some(cap));
        assert!(ticks.iter().all(|t| t.full_refresh));
        assert!(save == expected, "delta capacity {cap}");
    }
}

/// 272 × 256 columns (69,632) of soil over bedrock under the downpour: rain lands on every
/// column and soaks in, so a tick writes a cell a column, more than the smallest delta list
/// the device lays out (65,536) holds.
fn soaked() -> World {
    let mut w = reservoir_config(272, 256, 6);
    for z in 0..256 {
        for x in 0..272 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    w
}

#[test]
fn water_lean_a_whole_field_readback_leaves_the_delta_lists_world() {
    if device().is_none() {
        return;
    }
    // A list that holds every cell, and the smallest list: its ticks read the whole field
    // back and settle infiltration from the receipts.
    let (listed, ticks) = run(soaked, |_, _| {}, 3, 3, Some(1 << 20));
    assert!(ticks.iter().all(|t| !t.full_refresh), "fixture: the large list overflowed");
    let (again, _) = run(soaked, |_, _| {}, 3, 3, Some(1 << 20));
    assert!(again == listed, "fixture: the device does not repeat itself on this world");
    let (whole, ticks) = run(soaked, |_, _| {}, 3, 3, Some(1 << 16));
    assert!(
        ticks.iter().any(|t| t.full_refresh && t.infiltration_columns > 0),
        "fixture: no tick read the whole field back while the soil took water ({:?})",
        ticks.iter().map(|t| (t.deltas, t.full_refresh)).collect::<Vec<_>>()
    );
    assert!(whole == listed, "the whole-field readback left the delta list's world");
}

/// The CPU's tick of water, as the chained sim runs it.
fn cpu_tick(w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / f64::from(substeps);
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, 1);
        water::fall(w, 1);
        if due {
            water::exchange(w, 1);
        }
    }
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
}

/// The faces as `f32` bits (the device's own precision; widening to `f64` is exact).
fn bits(x: &[f64], z: &[f64]) -> Vec<[u32; 2]> {
    x.iter().zip(z).map(|(&a, &b)| [(a as f32).to_bits(), (b as f32).to_bits()]).collect()
}

/// Seven GPU ticks no reader looks at, with a full re-upload after the third (the device's
/// state forgotten, so the next checkpoint starts again from the world's faces).
fn unread(leg: &mut GpuLeg) -> World {
    let mut w = reservoir();
    for t in 0..7 {
        if t == 3 {
            leg.reset();
        }
        edits(&mut w, t);
        water::begin(&mut w);
        let mut read = |_: &World| {};
        tick(leg, &mut w, 3, Some(&mut read));
    }
    w
}

#[test]
fn water_lean_unread_checkpoints_hold_the_dense_discharge_through_a_drop_and_a_cpu_tick() {
    let Some(mut kept) = device() else { return };
    let mut a = unread(&mut kept);
    let dense: Vec<[u32; 2]> = kept.water().unwrap().read_q(kept.gpu()).unwrap().iter().map(|q| [q[0].to_bits(), q[1].to_bits()]).collect();
    assert!(dense.iter().filter(|q| q[0] != 0 || q[1] != 0).count() > 50, "fixture: the pipes are flowing");
    let (x, z, _) = a.pipe_faces();
    assert_eq!(bits(x, z), dense, "the world's faces after unread ticks are not the device's");
    cpu_tick(&mut a);
    books(&a, "after a CPU tick");

    // The same run with the device dropped before anything read its last checkpoint.
    let mut gone = device().unwrap();
    let mut b = unread(&mut gone);
    drop(gone);
    let saved = World::load(&b.save()).expect("loads");
    let (x, z, _) = saved.pipe_faces();
    assert_eq!(bits(x, z), dense, "the save after the drop lost the checkpoint's faces");
    cpu_tick(&mut b);
    assert!(b.save() == a.save(), "a CPU tick after the drop left the one after a dense read");
}

/// Each checkpoint is written by the tick that publishes it, so a face that changed in the
/// tick before and is still since must reach it too. A basin under a pour, read densely after
/// every tick; after fifty ticks its water is taken out, so the moving faces stop (a dry
/// column passes nothing) in one tick and hold from then on.
#[test]
fn water_lean_every_checkpoint_holds_the_faces_that_changed_a_tick_before() {
    let Some(mut leg) = device() else { return };
    let mut w = weather_config(24, 6, 6, 0.0);
    for z in 0..6 {
        for x in 0..24 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
        }
    }
    let mut previous: Vec<[u32; 2]> = Vec::new();
    let (mut moved_then_still, mut flowing) = (0usize, 0usize);
    let mut changed_last: Vec<bool> = Vec::new();
    for t in 0..60u32 {
        if t == 0 {
            w.apply(Command::AddWater { x: 4, y: 3, z: 2, volume_m3: 2.0 });
        }
        if t == 50 {
            for i in 0..w.view().free.len() {
                let f = w.view().free[i];
                if f > 0.0 {
                    let (x, y, z) = w.config().coords(i);
                    w.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: f });
                }
            }
            assert_eq!(w.view().free.iter().sum::<f64>(), 0.0, "fixture: the basin drained");
        }
        water::begin(&mut w);
        let mut read = |_: &World| {};
        tick(&mut leg, &mut w, 2, Some(&mut read));
        let dense: Vec<[u32; 2]> = leg.water().unwrap().read_q(leg.gpu()).unwrap().iter().map(|q| [q[0].to_bits(), q[1].to_bits()]).collect();
        let (x, z, _) = w.pipe_faces();
        assert_eq!(bits(x, z), dense, "tick {t}: the world's faces are not the device's");
        if previous.len() == dense.len() {
            let changed: Vec<bool> = dense.iter().zip(&previous).map(|(a, b)| a != b).collect();
            if changed_last.len() == changed.len() {
                moved_then_still += changed_last.iter().zip(&changed).filter(|(a, b)| **a && !**b).count();
            }
            flowing += changed.iter().filter(|&&c| c).count();
            changed_last = changed;
        }
        previous = dense;
    }
    assert!(flowing > 100, "fixture: the faces moved ({flowing})");
    assert!(moved_then_still > 20, "fixture: faces that changed and then held ({moved_then_still})");
}
