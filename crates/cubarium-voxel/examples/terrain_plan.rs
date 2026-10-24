//! Geometry and static walk timing/audit for labd; no GPU, water rest, or ecology.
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
    Ok(())
}
