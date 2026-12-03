//! SIM3X-LAKE test pass (independent): lake floor seepage, batched once a slow water period,
//! on the GPU water path. The seepage runs on the CPU after the device's tick
//! (`water::slow_phases`), so the cells it changes must reach the device with the next
//! tick's upload. Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1` and skips without it.

use cubarium_voxel::registry::toml::Value;
use cubarium_voxel::{Command, Config, Landform, Terrarium, World, water};
use cubarium_water_gpu::ONE;
use cubarium_water_gpu::leg::GpuLeg;

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

/// Every cell of the world's free water is the device's, unit for unit.
fn mirror_is_device(leg: &GpuLeg, w: &World) {
    let dev = leg.water().expect("a device state").read_free(leg.gpu()).expect("read back");
    let free = &w.view().free;
    assert_eq!(dev.len(), free.len());
    for (i, (&d, &f)) in dev.iter().zip(free.iter()).enumerate() {
        let u = (f * f64::from(ONE)).round() as u32;
        assert_eq!(d, u, "tick {}: cell {i}: device {d} units, mirror {f}", w.tick());
    }
}

/// The sim's tick with the GPU leg: the device's water, its mirror checked, then the CPU's
/// slow phases (where the seepage runs) on water steps.
fn gpu_tick(leg: &mut GpuLeg, w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    mirror_is_device(leg, w);
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
}

fn books(w: &World, what: &str) {
    let v = w.view();
    let r = v.total_residual();
    assert!(r.abs() <= 1e-9 * v.total_water_m3().max(1.0), "{what}: residual {r} m³ of {} m³", v.total_water_m3());
}

/// The small terrarium (a lake joined to the aquifer through its floor), with the floor's
/// conductance `k` set explicitly and 0.3 of a cell poured over every lake column so the lake
/// stands over its table and seeps down.
fn lake_world(k: f64) -> World {
    let mut w = World::new(Config {
        width: 160,
        height: 72,
        depth: 24,
        voxel_m: 0.125,
        seed: 1,
        slow_water_every: 20,
        landform: Landform::Terrarium(Terrarium::SMALL),
        ..Config::default()
    });
    assert!(!w.lake_drain().is_empty(), "fixture: the terrarium has a lake floor drain");
    w.set_loaded_knob("world.lake_drain_m2_per_s", Value::Float(k)).expect("the knob is admitted");
    let cell = w.config().voxel_volume();
    for (x, y, z) in w.lake_drain().to_vec() {
        let mut top = y;
        while top + 1 < w.config().height && w.view().free[w.config().index(i64::from(x), top, z)] >= 0.99 {
            top += 1;
        }
        w.apply(Command::AddWater { x: i64::from(x), y: top, z, volume_m3: 0.3 * cell });
    }
    w
}

/// **The cells a batched seepage call changes reach the device.** A lake world at k 0.5 m²/s
/// and its twin with the floor sealed (k 0) step 60 ticks (three slow periods) on the GPU leg.
/// After every device tick the CPU mirror is the device's water unit for unit and the books
/// close to 1e-9 of the water: a seepage write the next upload missed would leave the device
/// holding water the aquifer was already credited with, so either the mirror disagrees with
/// the device or, after the readback, the books are off by the call's whole volume. The
/// writes go up as cell writes, not a full re-upload. For those checks to have teeth the
/// seepage must have run on this path and moved far more than the books' tolerance: the open
/// lake's aquifer must end over the sealed twin's by at least a thousand times it.
#[test]
fn batched_lake_seepage_reaches_the_device_and_the_books_close() {
    let Some(mut leg) = device() else { return };
    let mut sealed_leg = device().expect("a second leg");
    const K: f64 = 0.5;
    let mut w = lake_world(K);
    let mut sealed = w.clone();
    sealed.set_loaded_knob("world.lake_drain_m2_per_s", Value::Float(0.0)).expect("the knob is admitted");
    for t in 0..60u32 {
        gpu_tick(&mut leg, &mut w);
        books(&w, &format!("open lake, tick {t}"));
        gpu_tick(&mut sealed_leg, &mut sealed);
        books(&sealed, &format!("sealed lake, tick {t}"));
    }
    assert_eq!(leg.uploads, 1, "the device took full uploads after the first: the seepage cells did not go up as cell writes");
    let seeped = w.view().aquifer_m3 - sealed.view().aquifer_m3;
    let tolerance = 1e-9 * w.view().total_water_m3().max(1.0);
    println!("60 ticks: the open lake's aquifer stands {seeped:.5} m³ over the sealed twin's (books tolerance {tolerance:.2e} m³)");
    assert!(seeped >= 1e3 * tolerance, "seepage on the GPU path moved {seeped} m³ in three periods, against a books tolerance of {tolerance}");
}
