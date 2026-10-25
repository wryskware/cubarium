//! Geometry and static walk timing/audit for labd; no GPU, water rest, or ecology.
//! `terrain_plan SEED [CONFIG] [TOP_MAP.png [RAW.bin]]`: the optional PNG is a hillshaded top
//! view (water in blue) for a quick headless look at the composition; RAW is the surface and
//! wet mask for offline views.
use cubarium_voxel::{
    Config, Topology,
    terrain_plan::{Settings, prepare},
};
fn main() -> anyhow::Result<()> {
    let seed = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1".into())
        .parse()?;
    let mut c = Config {
        seed,
        width: 512,
        depth: 512,
        height: 128,
        voxel_m: 0.125,
        topology: Topology::Torus,
        ..Config::default()
    };
    if let Some(path) = std::env::args().nth(2) {
        c = cubarium_voxel::world_config_from_file(std::path::Path::new(&path))
            .map_err(anyhow::Error::msg)?;
        c.seed = seed;
    }
    let settings = match &c.landform {
        cubarium_voxel::Landform::Planned(s) => s.clone(),
        _ => Settings::default(),
    };
    let plan = settings.layout(&c);
    let clock = std::time::Instant::now();
    let made = prepare(&c, &settings, &plan)?;
    let geometry_s = clock.elapsed().as_secs_f64();
    let walk_clock = std::time::Instant::now();
    let routes = made.walk_routes(0.5);
    let mass_routes = made.report.stack.as_ref().map(|s| s.mass_routes(&made.volume, 0.5));
    let walk_s = walk_clock.elapsed().as_secs_f64();
    let total: usize = routes.iter().map(|r| r.faces).sum();
    let largest = routes.first().copied().unwrap_or_default();
    println!(
        "seed={seed} geometry_s={geometry_s:.6} static_walk_s={walk_s:.6} total_s={:.6} report={:?}",
        geometry_s + walk_s,
        made.report
    );
    println!(
        "walk_gate={} coverage={} largest={largest:?}",
        routes.iter().any(|r| r.round_x && r.seam_x && r.seam_z),
        largest.faces as f64 / total.max(1) as f64
    );
    if settings.massif.is_some() {
        println!("massif spring_y={} river_columns={} foot_lake_y={}", made.spring.1, made.river.len(), made.lake_datum_y - 1);
    }
    for site in &made.sites {
        println!(
            "intent={} level_y={} capacity_m3={:.6} columns={} leaf_spill_m={} leaf_spill_edge={:?}",
            site.intent,
            site.level_y,
            site.capacity_m3,
            site.columns.iter().filter(|&&b| b).count(),
            made.basins.basins[site.basin].spill_m,
            made.basins.basins[site.basin].spill_edge
        );
    }
    // The same descriptive readouts the stills sheets print, from the static geometry:
    // the intended water is every site's columns at its level.
    let surface: Vec<f64> = made.volume.surface.iter().map(|&y| (y + 1) as f64 * c.voxel_m).collect();
    let mut wet = vec![false; surface.len()];
    for site in &made.sites {
        for (i, &v) in site.columns.iter().enumerate() {
            wet[i] |= v;
        }
    }
    let read = cubarium_voxel::terrain_stack::readouts(&surface, &wet, c.wrap(), c.voxel_m, 4);
    let storeys = made.report.stack.as_ref().map(|s| s.storeys.clone()).unwrap_or_default();
    println!(
        "readouts: {read} | levels per upland {} | geometry {geometry_s:.2} s",
        if storeys.is_empty() { "-".to_string() } else { format!("{storeys:?}") }
    );
    if let (Some(routes), Some(stack)) = (&mass_routes, &made.report.stack) {
        println!(
            "mass_routes={}/{} per_mass={routes:?} mass_top_m={:?} table_m={} water_share={:.3} arches={} halls={} undercut_cells={} spring_drop_m={:.2}",
            routes.iter().filter(|&&r| r).count(),
            routes.len(),
            stack.mass_top_m.iter().map(|h| (h * 100.0).round() / 100.0).collect::<Vec<_>>(),
            stack.table_m,
            stack.water_share,
            stack.arches,
            stack.halls,
            stack.undercut_cells,
            stack.spring_drop_m
        );
        println!("spread: {}", stack.spread());
        match &stack.tarn {
            Some(t) => println!(
                "tarn centre_m={:?} toward={:?} sill_m={:.2} drop_m={:.2} sheer_m={:.2} area_m2={:.2} volume_m3={:.3} feed_m3_per_s={} raised={:?}",
                t.centre_m, t.toward, t.sill_m, t.drop_m, t.sheer_m, t.area_m2, t.volume_m3, t.feed_m3_per_s, made.raised
            ),
            None => println!("tarn none: the spring rises on the tallest upland"),
        }
    }
    println!(
        "largest_component faces={} round_x={} round_z={} seam_x={} seam_z={}",
        largest.faces, largest.round_x, largest.round_z, largest.seam_x, largest.seam_z
    );
    if let Some(path) = std::env::args().nth(3) {
        top_map(&c, &surface, &wet, std::path::Path::new(&path))?;
    }
    // `RAW.bin`: the surface (f32 m, x fastest) then the wet mask (u8), for offline views.
    if let Some(path) = std::env::args().nth(4) {
        let mut bytes: Vec<u8> = surface.iter().flat_map(|&h| (h as f32).to_le_bytes()).collect();
        bytes.extend(wet.iter().map(|&b| u8::from(b)));
        std::fs::write(&path, bytes)?;
    }
    Ok(())
}

/// Hillshaded top view, x right and z down, water blue, contour every metre.
fn top_map(c: &Config, h: &[f64], wet: &[bool], path: &std::path::Path) -> anyhow::Result<()> {
    let (w, d) = (c.width as usize, c.depth as usize);
    let at = |x: i64, z: i64| h[(z.rem_euclid(d as i64) as usize) * w + x.rem_euclid(w as i64) as usize];
    let mut px = Vec::with_capacity(w * d * 3);
    for z in 0..d as i64 {
        for x in 0..w as i64 {
            let i = z as usize * w + x as usize;
            let gx = (at(x + 1, z) - at(x - 1, z)) / (2.0 * c.voxel_m);
            let gz = (at(x, z + 1) - at(x, z - 1)) / (2.0 * c.voxel_m);
            let n = [-gx, 1.0, -gz];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let sun = [-0.5f64, 0.7, -0.5];
            let sl = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
            let lam = ((n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2]) / (len * sl)).clamp(0.0, 1.0);
            let f = (h[i] / 16.0).clamp(0.0, 1.0);
            let base = [0.24 + 0.28 * f, 0.20 + 0.26 * f, 0.52 + 0.28 * f];
            let contour = at(x, z).floor() != at(x + 1, z).floor() || at(x, z).floor() != at(x, z + 1).floor();
            let mut col = base.map(|b| b * (0.35 + 0.85 * lam) * if contour { 0.75 } else { 1.0 });
            if wet[i] {
                col = [0.45, 0.75, 0.88];
            }
            px.extend(col.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    let f = std::fs::File::create(path)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, d as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(&px)?;
    Ok(())
}
