//! TERRAIN-P01 fixed-camera stills, adapted from torus_stills and SC2's camera set.
//! Headless only. Run through labd; first GPU render is bounded to 160x90.
//! `terrain_plan_stills OUT CONFIG SEED [W H [FLOW_TICKS]]`, at most 2560x1440.
//! Art direction: design/art-direction/Cubarium_Art_Direction_v0.1.md.
//! Geometry and populated views use the same founded water, camera and light. On a stacked
//! map the spring's fall and each arch get their own cameras, and a `flowing` stage steps
//! the populated world `FLOW_TICKS` ticks (default 1200) so the spring runs before the
//! fall is drawn again.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, RenderCore, SunPath};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;

#[derive(Clone)]
struct View {
    name: String,
    label: String,
    camera: CoreCamera,
}

fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    for _ in 0..16 {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("renderer refused pack");
        }
        if !sink.light_pending() {
            sink.set_clock(sim.world().tick(), 0.0);
            // One finished frame before the render core reads the renderer's world (as torus_stills does).
            return sink.render();
        }
        // Larger maps may need a longer bounded sky bake than the 512-square stills.
        let sky_wait_s = std::env::var("CUBARIUM_SKY_WAIT_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(120);
        if !sink.wait_sky(std::time::Duration::from_secs(sky_wait_s)) {
            bail!("sky bake exceeded {sky_wait_s} s");
        }
        sink.land_shafts();
    }
    bail!("lighting did not become ready in its bounded staging budget")
}

/// Draw `views` of `sim`, each settled over a few frames, into `out`.
fn draw(
    cfg: &VoxelConfig,
    sim: &Sim,
    views: &[View],
    size: (u32, u32),
    out: &std::path::Path,
    log: &mut String,
) -> Result<()> {
    let proj = Projection::new(
        cfg.tilt_degrees,
        cfg.px_per_voxel,
        cfg.raster_height,
        &cfg.sim.world,
    )?;
    let mut sink = VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, sim)?;
    stage(&mut sink, sim)?;
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    // Terrain review judges shapes: no torus distance haze over the far laps.
    core.set_torus_haze(false, 0.0, 0.25, 2.0);
    let mut look = free_cam::app_look();
    look.sun = SunPath::March;
    // The app's water (screen water following the weather by default), as the free camera
    // applies it (hosted.rs), so map reviews show the water the game draws.
    cfg.water.apply(&mut look)?;
    log.push_str(&format!("water look {:?}\n", cfg.water.look));
    let (gpu, renderer) = sink.renderer_parts();
    core.sync_meshes(gpu, renderer, sink.cells())?;
    log.push_str(&format!("device {}\n", gpu.name));
    let probe_size = (160, 90);
    core.render(
        gpu,
        renderer,
        &views[0].camera.view(probe_size),
        look,
        probe_size,
    )?;
    for v in views {
        let view = v.camera.view(size);
        let mut rgba = Vec::new();
        for _ in 0..6 {
            rgba = core.render(gpu, renderer, &view, look, size)?.0;
        }
        cubarium_gpu::target::write_png(
            &out.join(format!("{}.png", v.name)),
            size.0,
            size.1,
            &rgba,
        )?;
        log.push_str(&format!(
            "{}: focus {:?} yaw {} pitch {}\n",
            v.name, v.camera.focus, v.camera.yaw_deg, v.camera.pitch_deg
        ));
    }
    // What the device holds after these views (the world volume among it), for the cost of
    // a taller world; `None` on a backend without an allocator report.
    match gpu.memory_report() {
        Some(m) => log.push_str(&format!("gpu_memory world {}x{}x{}: {}", cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, m.table(12))),
        None => log.push_str("gpu_memory: no allocator report on this backend\n"),
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        bail!("terrain_plan_stills OUT CONFIG SEED [W H [FLOW_TICKS]]");
    }
    let out = PathBuf::from(&args[0]);
    let config = PathBuf::from(&args[1]);
    let seed: u64 = args[2].parse()?;
    let size = match (args.get(3), args.get(4)) {
        (Some(w), Some(h)) => (w.parse::<u32>()?, h.parse::<u32>()?),
        _ => (960, 540),
    };
    let flow_ticks: u32 = args.get(5).map(|t| t.parse()).transpose()?.unwrap_or(1200);
    if size.0 > 2560 || size.1 > 1440 {
        bail!("capture exceeds the still lane bound");
    }
    let text = std::fs::read_to_string(&config).with_context(|| config.display().to_string())?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(&out)?;
    let params = params_of(&cfg, &[])?;
    let at = Instant::now();
    let founded = found_habitat(
        &cfg.sim.world,
        &LayerConfig::new(&params, cfg.sim.world.voxel_m),
        params.fauna.founder_counts(),
        Seeds::from(seed),
        false,
    );
    let mut log = format!(
        "seed={seed} founding_s={:.6} accepted={} warnings={:?}\n",
        at.elapsed().as_secs_f64(),
        founded.accepted,
        founded.warnings
    );
    log.push_str(&format!(
        "food_route_acceptance={:#?}\n",
        founded.seeded.acceptance
    ));
    let world = &founded.world;
    let c = world.config();
    if !c.topology.wraps_z() {
        bail!("capture requires a torus");
    }
    // The planned map's own geometry (the same as founded): its spring course and arches
    // place the extra cameras.
    let made = match &c.landform {
        cubarium_voxel::Landform::Planned(settings) => {
            let clock = Instant::now();
            let made = cubarium_voxel::terrain_plan::prepare(c, settings, &settings.layout(c))?;
            Some((made, clock.elapsed().as_secs_f64()))
        }
        _ => None,
    };
    let routes = cubarium_voxel::walk::torus_routes(world, 0.5);
    let total: usize = routes.iter().map(|r| r.faces).sum();
    let largest = routes.first().copied().unwrap_or_default();
    let lake = cubarium_voxel::hydrate::lake(world);
    let settled_water_gate = c.landform.water().is_none_or(|water| {
        lake.visible_m2 >= water.min_lake_m2
            && cubarium_voxel::hydrate::tier_pools(&cubarium_voxel::hydrate::pools(world), lake.level_y)
                >= water.min_tier_pools as usize
    });
    log.push_str(&format!("settled_water_gate={settled_water_gate}\n"));
    let walk = routes.iter().any(|r| r.round_x && r.seam_x && r.seam_z);
    log.push_str(&format!("walk_gate={walk} largest_coverage={} round_x={} round_z={} lake_m2={} ledger_residual={}\n",
        largest.faces as f64 / total.max(1) as f64, largest.round_x, largest.round_z, lake.visible_m2, world.view().total_residual()));
    // Descriptive readouts, the same on every map type's sheet (not gates): the founded
    // surface, and every column holding standing water.
    let wet: Vec<bool> = {
        let view = world.view();
        let min_fill = c.landform.water().map_or(0.05, |w| w.pool_min_fill);
        let mut surface_m = Vec::with_capacity((c.width * c.depth) as usize);
        let mut wet = Vec::with_capacity((c.width * c.depth) as usize);
        for z in 0..c.depth {
            for x in 0..c.width {
                surface_m.push(view.surface_y(x as i64, z).map_or(0.0, |y| (y + 1) as f64 * c.voxel_m));
                wet.push((0..c.height).any(|y| view.free_at(x as i64, y, z) >= min_fill));
            }
        }
        let min_cells = c.landform.water().map_or(4, |w| w.min_pool_cells as usize);
        let read = cubarium_voxel::terrain_stack::readouts(&surface_m, &wet, c.wrap(), c.voxel_m, min_cells);
        let (geometry_s, storeys) = match &made {
            Some((made, seconds)) => (
                format!("{seconds:.2} s"),
                made.report.stack.as_ref().map_or("-".to_string(), |s| format!("{:?}", s.storeys)),
            ),
            None => ("-".to_string(), "-".to_string()),
        };
        log.push_str(&format!("readouts: {read} | levels per upland {storeys} | geometry {geometry_s}\n"));
        if let Some(stack) = made.as_ref().and_then(|(made, _)| made.report.stack.as_ref()) {
            log.push_str(&format!("spread: {}\n", stack.spread()));
        }
        wet
    };
    if let cubarium_voxel::Landform::Planned(settings) = &c.landform {
        let plan = settings.layout(c);
        let view = world.view();
        let surface: Vec<f64> = (0..c.depth)
            .flat_map(|z| (0..c.width).map(move |x| (x, z)))
            .map(|(x, z)| {
                view.surface_y(x as i64, z)
                    .map_or(0.0, |y| (y + 1) as f64 * c.voxel_m)
            })
            .collect();
        let basins = cubarium_voxel::terrain_plan::basins::analyze(&surface, c.wrap(), c.voxel_m);
        // The stacked map's table lake is every hollow under its area-share table: its
        // standing water is the founded wet columns, not one intent's footprint.
        let mut wet_intent_columns = if settings.stack.is_some() { wet.clone() } else { vec![false; surface.len()] };
        let intents = if settings.stack.is_some() { &plan.basins[..0] } else { &plan.basins[..] };
        for (id, intent) in intents.iter().enumerate() {
            let (x, z) = c
                .wrap_m()
                .canon(
                    plan.origin_m[0] + intent.position_m[0],
                    plan.origin_m[1] + intent.position_m[1],
                )
                .unwrap();
            let start = (z / c.voxel_m).floor() as usize * c.width as usize
                + (x / c.voxel_m).floor() as usize;
            let mask = cubarium_voxel::terrain_plan::basins::footprint(
                &surface,
                c.wrap(),
                basins.basins[basins.labels[start]].minimum,
                intent.level_m,
            );
            let mut wet_columns = 0usize;
            let mut volume_m3 = 0.0;
            for (i, &inside) in mask.iter().enumerate() {
                if !inside {
                    continue;
                }
                let (x, z) = (i % c.width as usize, i / c.width as usize);
                let mut water = 0.0;
                for y in (surface[i] / c.voxel_m) as u32..c.height {
                    water += view.free_at(x as i64, y, z as u32);
                }
                wet_columns += usize::from(water > 0.0);
                wet_intent_columns[i] |= water > 0.0;
                volume_m3 += water * c.voxel_m.powi(3);
            }
            log.push_str(&format!(
                "basin={id} principal={} wet_area_m2={} water_m3={volume_m3}\n",
                intent.principal,
                wet_columns as f64 * c.cell_area()
            ));
        }
        let faces: Vec<_> = (0..c.depth)
            .flat_map(|z| (0..c.width).map(move |x| (x, z)))
            .flat_map(|(x, z)| {
                view.supports_in_column(x as i64, z)
                    .into_iter()
                    .map(move |y| (x, y, z))
            })
            .collect();
        let components = cubarium_voxel::walk::components_on(
            &faces,
            c.wrap(),
            cubarium_voxel::walk::climb_voxels(0.5, c.voxel_m),
            &[],
        );
        let mut sizes = std::collections::BTreeMap::new();
        for &id in &components {
            *sizes.entry(id).or_insert(0usize) += 1;
        }
        let main = sizes.into_iter().max_by_key(|&(_, n)| n).map(|(id, _)| id);
        let (mut shore, mut reachable) = (0usize, 0usize);
        for (&(x, y, z), id) in faces.iter().zip(components) {
            let col = z as usize * c.width as usize + x as usize;
            if !wet_intent_columns[col]
                && view.water_depth_m(x as i64, y, z) == 0.0
                && c.wrap()
                    .neighbours4(col)
                    .iter()
                    .any(|&j| wet_intent_columns[j])
            {
                shore += 1;
                reachable += usize::from(main == Some(id));
            }
        }
        log.push_str(&format!(
            "shore_faces={shore} shore_faces_in_largest_component={reachable}\n"
        ));
    }
    let (w, d) = (c.width as f32, c.depth as f32);
    // A quarter of the world's height, but never over a quarter of 16 m: a taller world (the
    // round-5 stack is 32 m) is framed as the 16 m one was.
    let focus = [w * 0.5, (c.height as f32).min(16.0 / c.voxel_m as f32) * 0.25, d * 0.5];
    let cam = |f, yaw, pitch, across| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let mut views = Vec::new();
    for (name, yaw) in [
        ("side-0", 0.0),
        ("side-90", 90.0),
        ("side-180", 180.0),
        ("side-270", 270.0),
    ] {
        views.push(View {
            name: name.into(),
            label: format!("seed {seed} | {yaw}° / 35°"),
            camera: cam(focus, yaw, 35.0, w.max(d) * 1.1),
        });
    }
    for (name, label, f, yaw, pitch, across) in [
        ("low", "12 deg low view", focus, 30.0, 12.0, w.max(d) * 1.1),
        ("top", "top view", focus, 0.0, 89.0, w.max(d) * 1.1),
        (
            "seam-x",
            "x seam",
            [0.0, focus[1], d * 0.5],
            0.0,
            35.0,
            w * 0.55,
        ),
        (
            "seam-z",
            "z seam",
            [w * 0.5, focus[1], 0.0],
            90.0,
            35.0,
            w * 0.55,
        ),
        (
            "corner",
            "x/z corner",
            [0.0, focus[1], 0.0],
            45.0,
            35.0,
            w * 0.55,
        ),
    ] {
        views.push(View {
            name: name.into(),
            label: format!("seed {seed} | {label}"),
            camera: cam(f, yaw, pitch, across),
        });
    }
    // The spring's fall into the lake, seen from the lake's end of its course: focused half
    // way down the drop, where the course first passes below it.
    let v = c.voxel_m as f32;
    if let Some((made, _)) = &made {
        let view = world.view();
        let (sx, sy, sz) = made.spring;
        let lake_y = made.lake_datum_y as f32;
        let mid_y = 0.5 * (sy as f32 + lake_y);
        let surf = |x: u32, z: u32| view.surface_y(x as i64, z).map_or(0.0, |y| (y + 1) as f32);
        let fall = made.river.iter().copied().find(|&(x, z)| surf(x, z) < mid_y).unwrap_or((sx, sz));
        let end = made.river.last().copied().unwrap_or((sx, sz));
        let wrapd = |a: f32, n: f32| a - n * (a / n).round();
        let toward = |from: (u32, u32)| (wrapd(sx as f32 - from.0 as f32, w), wrapd(sz as f32 - from.1 as f32, d));
        let (mut dx, mut dz) = toward(end);
        if dx.hypot(dz) < 8.0 {
            (dx, dz) = toward(fall);
        }
        let yaw = dx.atan2(dz).to_degrees();
        let drop = sy as f32 - lake_y;
        let focus = [fall.0 as f32 + 0.5, mid_y, fall.1 as f32 + 0.5];
        log.push_str(&format!(
            "fall: spring ({sx}, {sy}, {sz}) lake row {lake_y} drop {:.2} m focus {focus:?} yaw {yaw:.1} course {} columns\n",
            drop * v,
            made.river.len()
        ));
        views.push(View {
            name: "fall".into(),
            label: format!("seed {seed} | the spring's fall ({:.1} m) into the lake", drop * v),
            camera: cam(focus, yaw, 18.0, (drop * 2.5).max(120.0)),
        });
        views.push(View {
            name: "fall-wide".into(),
            label: format!("seed {seed} | the fall, wide"),
            camera: cam(focus, yaw, 28.0, w * 0.45),
        });
        // The tarn and its fall side on: across the fall's bearing, so the sheet and the
        // bowl it leaves show in profile.
        if let Some(t) = made.report.stack.as_ref().and_then(|s| s.tarn.as_ref()) {
            let side = (t.toward[0] as f32).atan2(t.toward[1] as f32).to_degrees() + 90.0;
            let mid = [t.centre_m[0] as f32 / v + t.toward[0] as f32 * 24.0, mid_y, t.centre_m[1] as f32 / v + t.toward[1] as f32 * 24.0];
            views.push(View {
                name: "fall-side".into(),
                label: format!("seed {seed} | the tarn and its fall, side on"),
                camera: cam(mid, side, 22.0, (drop * 3.0).max(160.0)),
            });
        }
        // Each standing arch, across its deck through the opening, and from above at an angle.
        for (k, &(centre, top, u)) in made.report.stack.iter().flat_map(|s| s.arch_sites.iter()).enumerate() {
            let yaw = (-u[1] as f32).atan2(u[0] as f32).to_degrees();
            let focus = [centre[0] as f32 / v, top as f32 / v - 6.0, centre[1] as f32 / v];
            views.push(View {
                name: format!("arch-{k}"),
                label: format!("seed {seed} | arch {k}, through the opening"),
                camera: cam(focus, yaw, 20.0, 160.0),
            });
            views.push(View {
                name: format!("arch-{k}-above"),
                label: format!("seed {seed} | arch {k}, from above"),
                camera: cam(focus, yaw + 35.0, 40.0, 200.0),
            });
        }
    }
    let bare = out.join("bare");
    std::fs::create_dir_all(&bare)?;
    let sim = Sim::new(
        founded.world.clone(),
        cubarium_voxel_flora::Flora::new(params.flora.clone()),
        cubarium_voxel_fauna::Fauna::new(params.fauna),
        SimConfig::with_threads(4),
        None,
    );
    draw(&cfg, &sim, &views, size, &bare, &mut log)?;
    drop(sim);
    let populated = out.join("populated");
    std::fs::create_dir_all(&populated)?;
    let accepted = founded.accepted;
    let (height, v3) = (c.height, c.voxel_m.powi(3));
    let mut sim = Sim::new(
        founded.world,
        founded.flora,
        founded.fauna,
        SimConfig::with_threads(4),
        None,
    );
    draw(&cfg, &sim, &views, size, &populated, &mut log)?;
    // The spring running: step the populated world, then draw the fall again.
    let mut stages = vec!["bare", "populated"];
    if let Some((made, _)) = &made
        && flow_ticks > 0
    {
        let course = |sim: &Sim| {
            let view = sim.world().view();
            let mut m3 = 0.0;
            let mut wet = 0usize;
            for &(x, z) in &made.river {
                let col: f64 = (0..height).map(|y| view.free_at(x as i64, y, z)).sum();
                m3 += col * v3;
                wet += usize::from(col > 0.0);
            }
            (m3, wet)
        };
        let (m3, wet) = course(&sim);
        log.push_str(&format!("course water founded: {m3:.4} m3 over {wet}/{} columns\n", made.river.len()));
        log.push_str(&format!("{}\n", tarn_water(&sim, made, "founded")));
        let clock = Instant::now();
        for _ in 0..flow_ticks {
            sim.step();
        }
        let (m3, wet) = course(&sim);
        log.push_str(&format!(
            "course water after {flow_ticks} ticks ({:.1} s): {m3:.4} m3 over {wet}/{} columns\n",
            clock.elapsed().as_secs_f64(),
            made.river.len()
        ));
        log.push_str(&format!("{}\n", tarn_water(&sim, made, &format!("after {flow_ticks} ticks"))));
        let flowing = out.join("flowing");
        std::fs::create_dir_all(&flowing)?;
        let fall: Vec<View> = views
            .iter()
            .filter(|v| v.name.starts_with("fall") || v.name == "side-0")
            .map(|v| View { label: format!("{} | after {flow_ticks} ticks", v.label), ..v.clone() })
            .collect();
        draw(&cfg, &sim, &fall, size, &flowing, &mut log)?;
        stages.push("flowing");
    }
    let labels: String = stages
        .iter()
        .flat_map(|stage| {
            views
                .iter()
                .filter(move |v| *stage != "flowing" || v.name.starts_with("fall") || v.name == "side-0")
                .map(move |v| format!("{stage}/{}.png\t{} | {stage}\n", v.name, v.label))
        })
        .collect();
    std::fs::write(out.join("labels.tsv"), labels)?;
    std::fs::write(out.join("stills.txt"), log)?;
    std::fs::write(
        out.join("DONE"),
        format!("capture complete; founding_accepted={accepted} walk_gate={walk}\n"),
    )?;
    Ok(())
}

/// The tarn's water and the fall's: each declared raised lake's water against its capacity,
/// the aquifer the springs may still draw (over the stream's floor), and the falling water
/// along the course (wet open cells over an open cell not full: what the renderer draws as
/// falling water), with the columns across the fall's first drop that carry any.
fn tarn_water(sim: &Sim, made: &cubarium_voxel::terrain_plan::PreparedTerrain, stage: &str) -> String {
    let world = sim.world();
    let c = world.config();
    let view = world.view();
    let v3 = c.voxel_volume();
    let mut out = format!("water {stage}:");
    for (k, e) in cubarium_voxel::raised::extents(world).into_iter().enumerate() {
        match e {
            Some(e) => {
                let held: f64 = e.cells.iter().map(|&i| {
                    let (x, y, z) = c.coords(i);
                    view.free_at(x as i64, y, z)
                }).sum::<f64>() * v3;
                out.push_str(&format!(
                    " raised[{k}] level_y={} spill_y={:?} water_m3={held:.4} capacity_m3={:.4} feed_m3_per_s={}",
                    e.level_y,
                    e.spill_y,
                    e.cells.len() as f64 * v3,
                    c.raised_lakes[k].feed_m3_per_s
                ));
            }
            None => out.push_str(&format!(" raised[{k}] none")),
        }
    }
    let spare = c.aquifer_volume_for_head(world.aquifer_head_m()) - c.aquifer_volume_for_head(c.reentry_floor_head_m);
    out.push_str(&format!(
        " aquifer_head_m={:.4} stream_floor_head_m={:.4} aquifer_spare_m3={spare:.3} reservoir_m3={:.4}",
        world.aquifer_head_m(),
        c.reentry_floor_head_m,
        world.reservoir_m3()
    ));
    let falling = |x: i64, y: u32, z: u32| {
        y > 0 && view.free_at(x, y, z) > 0.0 && !view.is_solid(x, y - 1, z) && view.free_at(x, y - 1, z) < 1.0
    };
    let along: usize = made.river.iter().map(|&(x, z)| (1..c.height).filter(|&y| falling(x as i64, y, z)).count()).sum();
    out.push_str(&format!(" falling_cells_on_course={along}"));
    if let Some(t) = made.report.stack.as_ref().and_then(|s| s.tarn.as_ref()) {
        // The first course column more than a metre under the sill: the fall's first drop.
        let sill = (t.sill_m / c.voxel_m).round() as i32;
        let surf = |x: u32, z: u32| view.surface_y(x as i64, z).map_or(0, |y| y as i32 + 1);
        if let Some(&(fx, fz)) = made.river.iter().find(|&&(x, z)| surf(x, z) < sill - 8) {
            let n = [-t.toward[1], t.toward[0]];
            let across = (-12..=12)
                .filter(|&k| {
                    let x = (fx as f64 + n[0] * k as f64).round() as i64;
                    let z = ((fz as f64 + n[1] * k as f64).round() as i64).rem_euclid(c.depth as i64) as u32;
                    (1..c.height).any(|y| falling(x, y, z))
                })
                .count();
            out.push_str(&format!(" fall_columns_across={across}"));
        }
    }
    out
}
