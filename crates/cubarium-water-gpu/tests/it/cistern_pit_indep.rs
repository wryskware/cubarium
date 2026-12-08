//! CISTERN-3, the independent pass over the cistern's water (Wrysk, 2026-12-08: a pit dug into
//! the ground, lined with the ship's plastic film so it does not seep, a low stone kerb round its
//! rim and a plank lid over it with one open draw hatch; 3 x 3 cells inside, 4 deep, at the
//! game's 0.125 m cells, all below the ground it is placed on). Expectations come from that
//! requirement, never from the branch's output, and every world here keeps the shipped
//! `[world.materials]` rows (the liner's own row included): a test that swapped in a sealed row
//! would not see a liner that ships unsealed.
//!
//! - **The liner passes no water either way**, on the CPU (`World::step`, every phase: infiltration,
//!   drainage, the water table) and on the GPU water leg (`CUBARIUM_WATER_GPU_TESTS=1` on a GPU
//!   host): water standing in the pit stays in it over dry ground, and a pit below the water table
//!   stays dry. The same pit dug but not lined loses its water and fills from below, so both
//!   checks can see seepage.
//! - **The lid keeps ordinary rain out but for the hatch**, with the lid wet through (at its
//!   timber's field capacity, as an hour of drizzle leaves it): over the run the pit gains about
//!   the rain on the hatch's one column and not the lid's. The same wet lid with no rain gives the
//!   pit nothing, so what the rain run measures is rain.
//! - **Heavy rain** (the known open point: run-off into the hatch) is reported, not judged.

use cubarium_voxel::{Command, Config, DT, Material, World, water};
use cubarium_water_gpu::leg::GpuLeg;

/// The game's cell, metres.
const V: f64 = 0.125;
const W: u32 = 12;
const D: u32 = 12;
const H: u32 = 12;
/// The ground's top row (soil 1..=TOP over bedrock 0): the face the cistern is placed on.
const TOP: u32 = 7;
/// The footprint's low corner (x, z): the kerb's ring is 5 x 5 from here, the inside 3 x 3.
const O: u32 = 4;
const INNER: u32 = 3;
const DEEP: u32 = 4;
const TICKS: u32 = 400;

fn gpu_on() -> bool {
    let on = std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() == Some("1");
    if !on {
        eprintln!("cistern_pit_indep: GPU half skipped (CUBARIUM_WATER_GPU_TESTS=1 on a GPU host runs it)");
    }
    on
}

/// The shipped config at the game's cell, with only what a case names set: no spring, outlet,
/// stream or Core pump to bring water in or take it out.
fn config(rain: f64, head_m: f64) -> Config {
    Config {
        width: W,
        depth: D,
        height: H,
        voxel_m: V,
        seed: 11,
        rain_m_per_s: rain,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: head_m,
        // A deep aquifer: saturating the ground under the table barely lowers it, so the table
        // stands where the case puts it for the whole run (at the shipped 0.35 the soil's own
        // pores would take half its head).
        aquifer_porosity: if head_m > 0.0 { 50.0 } else { Config::default().aquifer_porosity },
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        ..Config::default()
    }
}

/// The pit's inside: x, z in O+1..=O+INNER, its DEEP courses the top of them the ground's own.
fn inside() -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    for y in TOP + 1 - DEEP..=TOP {
        for z in O + 1..=O + INNER {
            for x in O + 1..=O + INNER {
                out.push((x, y, z));
            }
        }
    }
    out
}

/// The draw hatch: the lid course's front (low z) row, its middle cell.
fn hatch() -> (u32, u32, u32) {
    (O + 1 + INNER / 2, TOP + 1, O + 1)
}

fn lid() -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    for z in O + 1..=O + INNER {
        for x in O + 1..=O + INNER {
            if (x, TOP + 1, z) != hatch() {
                out.push((x, TOP + 1, z));
            }
        }
    }
    out
}

fn set(w: &mut World, (x, y, z): (u32, u32, u32), material: Material) {
    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

/// Soil on bedrock with the cistern in it: the pit dug, its floor (one course under it) and its
/// walls (the cells beside it, course by course) lined when `lined` (left the dug ground's soil
/// when not), a stone kerb round the footprint on the ground and a timber lid over the inside but
/// the hatch.
fn cistern(c: Config, lined: bool) -> World {
    let mut w = World::empty(c);
    for z in 0..D {
        for x in 0..W {
            set(&mut w, (x, 0, z), Material::Bedrock);
            for y in 1..=TOP {
                set(&mut w, (x, y, z), Material::Soil);
            }
        }
    }
    for &cell in &inside() {
        set(&mut w, cell, Material::Air);
    }
    if lined {
        for z in O + 1..=O + INNER {
            for x in O + 1..=O + INNER {
                set(&mut w, (x, TOP - DEEP, z), Material::Liner);
            }
        }
        for y in TOP + 1 - DEEP..=TOP {
            for k in O + 1..=O + INNER {
                for (x, z) in [(O, k), (O + INNER + 1, k), (k, O), (k, O + INNER + 1)] {
                    set(&mut w, (x, y, z), Material::Liner);
                }
            }
        }
    }
    for z in O..=O + INNER + 1 {
        for x in O..=O + INNER + 1 {
            let ring = x == O || z == O || x == O + INNER + 1 || z == O + INNER + 1;
            if ring {
                set(&mut w, (x, TOP + 1, z), Material::StoneWall);
            }
        }
    }
    for cell in lid() {
        set(&mut w, cell, Material::TimberWall);
    }
    w
}

fn cell_m3() -> f64 {
    V * V * V
}

/// Free water in the pit's inside, m³.
fn in_pit(w: &World) -> f64 {
    let v = w.view();
    inside().into_iter().map(|(x, y, z)| v.free_at(i64::from(x), y, z)).sum::<f64>() * cell_m3()
}

/// Free water in the pit and the hatch cell over it (water on its way down), m³.
fn in_cistern(w: &World) -> f64 {
    let (x, y, z) = hatch();
    in_pit(w) + w.view().free_at(i64::from(x), y, z) * cell_m3()
}

/// Pore water held in liner cells anywhere, m³.
fn in_liner(w: &World) -> f64 {
    let v = w.view();
    let mut sum = 0.0;
    for y in 0..H {
        for z in 0..D {
            for x in 0..W {
                if v.material_at(i64::from(x), y, z) == Material::Liner {
                    sum += v.pore_water_m3(i64::from(x), y, z);
                }
            }
        }
    }
    sum
}

fn cpu_run(w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        w.step_with(1);
    }
}

/// The GPU leg's tick: its substep loop on the device, the slow phases (drainage, the water
/// table) on the host, as the game runs `water_backend = "gpu"`.
fn gpu_run(leg: &mut GpuLeg, w: &mut World, ticks: u32) {
    for _ in 0..ticks {
        water::begin(w);
        let due = w.water_due();
        let t = leg.step(w).expect("the GPU leg steps");
        assert_eq!(t.short, 0, "tick {}: the device lost track of water units", w.tick());
        if due {
            water::slow_phases(w, 1);
        }
        w.advance_tick();
    }
}

fn gpu_leg() -> GpuLeg {
    GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device")
}

/// Fill every inside cell to `share` of its volume.
fn fill(w: &mut World, share: f64) -> f64 {
    let mut put = 0.0;
    for (x, y, z) in inside() {
        put += w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: share * cell_m3() });
    }
    assert!((put - share * cell_m3() * inside().len() as f64).abs() < 1e-12, "fixture: the pit took the water");
    put
}

/// **Water in the lined pit stays in it over dry ground** (CPU and GPU), while the same pit dug
/// but unlined loses water into the soil within the run.
#[test]
fn a_lined_pit_keeps_its_water_out_of_dry_ground_on_the_cpu_and_the_gpu() {
    // The control: unlined, the soil under and beside the water takes it.
    let mut bare = cistern(config(0.0, 0.0), false);
    let put = fill(&mut bare, 0.5);
    cpu_run(&mut bare, TICKS);
    let lost = put - in_pit(&bare);
    assert!(lost > 0.01 * put, "an unlined pit lost {lost:.3e} of {put:.3e} m3: this fixture cannot see seepage");

    let mut cpu = cistern(config(0.0, 0.0), true);
    let put = fill(&mut cpu, 0.5);
    let mut worst: f64 = 0.0;
    for _ in 0..TICKS {
        cpu.step_with(1);
        worst = worst.max((in_pit(&cpu) - put).abs());
    }
    assert!(worst <= 1e-12 * put, "CPU: the lined pit's water moved by up to {worst:.3e} of {put:.3e} m3");
    assert_eq!(in_liner(&cpu), 0.0, "CPU: the liner took pore water");
    eprintln!("cistern_pit_indep: dry ground: unlined lost {:.1}% in {TICKS} ticks; lined CPU moved {worst:.1e} m3", 100.0 * lost / put);

    if gpu_on() {
        let mut leg = gpu_leg();
        let mut gpu = cistern(config(0.0, 0.0), true);
        let put = fill(&mut gpu, 0.5);
        gpu_run(&mut leg, &mut gpu, TICKS);
        // The device keeps water in 2^-30 of a cell: a relative 1e-6 is far above its rounding
        // and far below the unlined pit's loss.
        let moved = (in_pit(&gpu) - put).abs();
        assert!(moved <= 1e-6 * put, "GPU: the lined pit's water moved by {moved:.3e} of {put:.3e} m3");
        assert_eq!(in_liner(&gpu), 0.0, "GPU: the liner took pore water");
        eprintln!("cistern_pit_indep: dry ground: lined GPU moved {moved:.1e} m3");
    }
}

/// **A lined pit below the water table stays dry** (CPU and GPU), while the same pit unlined
/// fills from the saturated ground under it. The table stands in the pit's second course.
#[test]
fn a_lined_pit_below_the_water_table_stays_dry_on_the_cpu_and_the_gpu() {
    let floor_m = f64::from(TOP + 1 - DEEP) * V;
    let head = floor_m + 1.5 * V;
    let table_over_floor = |w: &World, who: &str| {
        assert!(w.aquifer_head_m() > floor_m + 0.5 * V, "{who}: the table fell to {} m, under the pit's floor course ({floor_m} m)", w.aquifer_head_m());
    };

    let mut bare = cistern(config(0.0, head), false);
    assert_eq!(in_pit(&bare), 0.0, "fixture: the unlined pit starts dry");
    cpu_run(&mut bare, TICKS);
    table_over_floor(&bare, "unlined");
    let came = in_pit(&bare);
    assert!(came > 0.5 * cell_m3(), "an unlined pit under the table took only {came:.3e} m3: this fixture cannot see groundwater come in");

    let mut cpu = cistern(config(0.0, head), true);
    assert_eq!(in_pit(&cpu), 0.0, "fixture: the lined pit starts dry");
    let mut most: f64 = 0.0;
    for _ in 0..TICKS {
        cpu.step_with(1);
        most = most.max(in_pit(&cpu));
    }
    table_over_floor(&cpu, "lined CPU");
    assert_eq!(most, 0.0, "CPU: groundwater came into the lined pit (at most {most:.3e} m3)");
    assert_eq!(in_liner(&cpu), 0.0, "CPU: the liner took pore water from the saturated ground");
    eprintln!("cistern_pit_indep: water table at {:.3} m: unlined took {came:.3e} m3, lined CPU none", cpu.aquifer_head_m());

    if gpu_on() {
        let mut leg = gpu_leg();
        let mut gpu = cistern(config(0.0, head), true);
        gpu_run(&mut leg, &mut gpu, TICKS);
        table_over_floor(&gpu, "lined GPU");
        assert_eq!(in_pit(&gpu), 0.0, "GPU: groundwater came into the lined pit");
        assert_eq!(in_liner(&gpu), 0.0, "GPU: the liner took pore water");
    }
}

/// The lid's timber wet to its field capacity: the pore water it holds after enough rain that
/// more would drain.
fn wet_lid(w: &mut World) {
    let row = w.config().materials.timber_wall;
    let want = row.field_capacity * row.pore_capacity * cell_m3();
    assert!(want > 0.0, "fixture: the lid's timber holds water (else this case is moot)");
    for cell in lid() {
        set(w, cell, Material::Air);
        let (x, y, z) = cell;
        w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: want });
        set(w, cell, Material::TimberWall);
        let held = w.view().pore_water_m3(i64::from(x), y, z);
        assert!((held - want).abs() <= 1e-9 * want, "fixture: a lid cell holds {held:.3e} of {want:.3e} m3");
    }
}

/// The cistern's gain over `TICKS` under rain `r` with its lid as `prep` leaves it, on the CPU
/// and (when on) the GPU.
fn rain_gain(r: f64, prep: fn(&mut World)) -> (f64, Option<f64>) {
    let mut cpu = cistern(config(r, 0.0), true);
    prep(&mut cpu);
    let start = in_cistern(&cpu);
    cpu_run(&mut cpu, TICKS);
    let c = in_cistern(&cpu) - start;
    let g = gpu_on().then(|| {
        let mut leg = gpu_leg();
        let mut gpu = cistern(config(r, 0.0), true);
        prep(&mut gpu);
        let start = in_cistern(&gpu);
        gpu_run(&mut leg, &mut gpu, TICKS);
        in_cistern(&gpu) - start
    });
    (c, g)
}

/// The rain on one column over the run, m³.
fn column(r: f64) -> f64 {
    r * f64::from(TICKS) * DT * V * V
}

/// **Ordinary rain reaches the pit through the hatch alone, even with the lid wet through.**
/// 2 mm an hour; the wet lid alone, with no rain, gives the pit nothing.
#[test]
fn ordinary_rain_on_a_wet_lid_reaches_the_pit_only_through_its_hatch() {
    let (dry_spell, g) = rain_gain(0.0, wet_lid);
    assert!(dry_spell.abs() <= 1e-15, "CPU: the wet lid alone gave the pit {dry_spell:.3e} m3");
    if let Some(g) = g {
        // A few of the device's units (2^-30 of a cell) of rounding, no more.
        let units = 16.0 * cell_m3() / f64::from(cubarium_water_gpu::ONE);
        assert!(g.abs() <= units, "GPU: the wet lid alone gave the pit {g:.3e} m3");
    }
    let r = 2e-3 / 3600.0;
    let col = column(r);
    let (c, g) = rain_gain(r, wet_lid);
    eprintln!(
        "cistern_pit_indep: ordinary rain, wet lid: CPU gained {:.2} hatch columns{}",
        c / col,
        g.map_or(String::new(), |g| format!(", GPU {:.2}", g / col))
    );
    // The hatch's column and no more than half a column besides; the lid's eight would be 9x.
    for (who, gain) in [("CPU", Some(c)), ("GPU", g)] {
        let Some(gain) = gain else { continue };
        assert!(gain >= 0.9 * col, "{who}: the pit gained {gain:.3e} m3, under the hatch's rain {col:.3e}");
        assert!(gain <= 1.5 * col, "{who}: the pit gained {gain:.3e} m3 = {:.2} hatch columns: rain on the lid reached it", gain / col);
    }
}

/// **Heavy rain, reported** (the known open point: water off the lid runs into the hatch): a dry
/// lid under 50 mm an hour and under a 360 mm an hour cloudburst; prints the gain in hatch
/// columns and in lid-and-hatch columns, and asserts only that rain came in.
#[test]
fn heavy_rain_on_the_lid_is_reported() {
    for r in [50e-3 / 3600.0, 1e-4] {
        let col = column(r);
        let (c, g) = rain_gain(r, |_| {});
        assert!(c > 0.0, "fixture: heavy rain reached the pit");
        eprintln!(
            "cistern_pit_indep: heavy rain {:.0} mm/h, dry lid: CPU gained {:.2} hatch columns (all {} columns of the inside: {:.2}){}",
            r * 3.6e6,
            c / col,
            INNER * INNER,
            c / (col * f64::from(INNER * INNER)),
            g.map_or(String::new(), |g| format!(", GPU {:.2} hatch columns", g / col))
        );
    }
}
