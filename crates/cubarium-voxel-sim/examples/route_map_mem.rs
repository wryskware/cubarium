//! FOUND-PEAK's route map memory probe: per lineage, the adult route map's face and mouth
//! column counts and the resident peak while it is built and held.
//! `route_map_mem [config=FILE.toml | preset=wide] [seed=1] [settle=0]`
use cubarium_voxel::{Preset, World};
use cubarium_voxel_fauna::{FaunaConfig, Founder, RouteMap};

fn status_bytes(key: &str) -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.split_whitespace().next()?.parse::<usize>().ok()))
        .unwrap_or(0)
        * 1024
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let mut config = if let Some(file) = get("config=") {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
        let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets: vec![] })?;
        p.world
    } else {
        Preset::find(get("preset=").unwrap_or("wide")).ok_or("no such preset")?.config()
    };
    config.seed = num("seed=", 1)?;
    let mut world = World::new(config);
    for _ in 0..num("settle=", 0)? {
        world.step_with(4);
    }
    let c = world.config();
    let cells = u64::from(c.width) * u64::from(c.height) * u64::from(c.depth);
    println!("world {}x{}x{} cells={cells}", c.width, c.height, c.depth);
    let fauna = FaunaConfig::default();
    let view = world.view();
    println!("lineage,faces,column_entries,map_heap_bytes_all,old_columns_and_by_column_model,rss_before,peak_during,secs");
    for f in Founder::ALL {
        let phys = fauna.founder(f);
        let before = status_bytes("VmRSS:");
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let t = std::time::Instant::now();
        let map = RouteMap::for_founder(&view, phys);
        let secs = t.elapsed().as_secs_f64();
        let peak = status_bytes("VmHWM:");
        // The layout before FOUND-PEAK, by its own growth rule: a `Vec<(i64, u32)>` per face
        // and a `Vec<usize>` per column in a hash map, each grown by pushes (capacity 4, then
        // doubling), the map's table at its 7/8 load.
        let cap = |n: usize| if n == 0 { 0 } else { n.next_power_of_two().max(4) };
        let mut per_column = vec![0usize; c.width as usize * c.depth as usize];
        let mut entries = 0usize;
        let mut old_columns = 0usize;
        for i in 0..map.faces.len() {
            let cols = map.mouth_columns(i);
            entries += cols.len();
            old_columns += 24 + 16 * cap(cols.len());
            for &(x, z) in &cols {
                per_column[z as usize * c.width as usize + x as usize] += 1;
            }
        }
        let keys = per_column.iter().filter(|&&n| n > 0).count();
        let table = if keys == 0 { 0 } else { (keys * 8 / 7 + 1).next_power_of_two() * (8 + 24 + 1) };
        let old_by_column: usize = table + per_column.iter().map(|&n| 8 * cap(n)).sum::<usize>();
        println!(
            "{},{},{entries},{},{},{before},{peak},{secs:.2}",
            f.name(),
            map.faces.len(),
            map.heap_bytes(),
            old_columns + old_by_column,
        );
        drop(map);
    }
    Ok(())
}
