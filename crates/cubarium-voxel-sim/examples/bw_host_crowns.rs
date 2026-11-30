//! Read BW-COVER checkpoints as JSON lines, without advancing the world.
//! A directory can be one checkpoint or a `run/ckpt` directory of retained checkpoints.

use std::path::{Path, PathBuf};

use cubarium_voxel_fauna::{
    Founder,
    larva::{LarvaHost, cover, crown_fullness, stand_hosts},
    surface_m,
};
use cubarium_voxel_flora::{FaceLayer, Species};
use cubarium_voxel_sim::saved;
use serde_json::json;

fn checkpoint_dirs(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if path.join("fauna.bin").is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut dirs = Vec::new();
    for entry in path.read_dir()? {
        let dir = entry?.path();
        if dir.join("fauna.bin").is_file() {
            dirs.push(dir);
        }
    }
    dirs.sort();
    if dirs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} contains no checkpoints", path.display()),
        ));
    }
    Ok(dirs)
}

fn read(path: &Path) -> anyhow::Result<()> {
    let frame = saved::load(path, &[]).map_err(anyhow::Error::msg)?;
    let world = frame.world.config();
    let fv = frame.flora.view();
    let av = frame.fauna.view();
    let bw = frame.fauna.config().founder(Founder::Bellwing);
    let larva = bw.larva.ok_or_else(|| anyhow::anyhow!("checkpoint has no bellwing larva rule"))?;
    let flight = bw.flight.ok_or_else(|| anyhow::anyhow!("checkpoint has no bellwing flight rule"))?;
    let rule = bw.core.reproduction;
    let tree = fv.config.species(Species::Vaulttree);
    let plant_index = Species::Vaulttree.index();
    let minute = frame.minute;
    let path = path.display().to_string();
    println!("{}", json!({
        "record": "checkpoint", "path": path, "minute": minute,
        "nest_search_m": flight.nest_search_m, "flight_ceiling_m": flight.band_max_m,
        "lay_reach_m": larva.lay_reach_m, "incubation_s": rule.incubation_s,
        "cover_full": larva.cover_full, "cover_shape": larva.cover_shape,
        "food_yield": larva.foliage_yield, "starve_s": larva.starve_s,
        "cumulative_tree_foliage_built": fv.ledger.foliage_built[plant_index],
        "cumulative_tree_foliage_taken": fv.ledger.foliage_taken[plant_index],
        "cumulative_larvae_tree_foliage_taken": av.ledger.larva.leaf_vaulttree,
        "ready_pool": av.larvae.pool_of(Founder::Bellwing).count,
    }));

    let mut hosts = Vec::new();
    for stand in fv.stands.iter().filter(|s| s.species == Species::Vaulttree) {
        let host = av.larvae.host(LarvaHost::Stand(stand.id));
        let (hatched, larval_tissue) = host.map_or((0.0, 0.0), |h| h.hatched(rule.incubation_s));
        let count = host.map_or(0.0, |h| h.count());
        let foliage = fv.edible_foliage(stand);
        let fullness = crown_fullness(&fv, stand);
        let layer_data = fv.layers(stand).collect::<Vec<_>>();
        let crown_low = layer_data.iter().filter(|l| l.stock > 0.0).map(|l| l.band_m[0]).min_by(f64::total_cmp);
        let rooted = surface_m(stand.site.y, world.voxel_m);
        let host_eligible = stand_hosts(&fv, stand);
        let under_ceiling = host_eligible
            && crown_low.is_some_and(|low| low - rooted <= flight.band_max_m);
        if under_ceiling {
            hosts.push((stand, fullness, count));
        }
        let cohorts = host.into_iter().flat_map(|h| &h.cohorts).map(|c| json!({
            "count": c.count, "age_s": c.age_s, "unfed_s": c.unfed_s, "tissue": c.organic,
        })).collect::<Vec<_>>();
        let layers = layer_data.iter().map(|l| json!({
            "stock": l.stock, "capacity": l.capacity, "floor": l.floor, "band_m": l.band_m,
        })).collect::<Vec<_>>();
        println!("{}", json!({
            "record": "tree", "path": path, "minute": minute,
            "id": stand.id, "site": [stand.site.x, stand.site.y, stand.site.z],
            "profile_stage": stand.profile_stage, "place": format!("{:?}", stand.place),
            "wood": stand.wood, "reserve": stand.reserve, "light": stand.light, "moisture": stand.moisture,
            "defence": stand.defence, "ground_mineral": fv.ground_at(stand.site).map(|g| g.mineral),
            "fresh_fullness": fullness, "fresh_cover": cover(&larva, fullness),
            "cached_fullness": host.map(|h| h.crown_fullness),
            "foliage": stand.foliage, "foliage_cap": tree.alpha * stand.wood,
            "edible_foliage": foliage, "layers": layers,
            "host_eligible": host_eligible, "under_flight_ceiling": under_ceiling,
            "plant_layer_match": fv.stand_in(stand.site, FaceLayer::Plant).is_some_and(|s| s.id == stand.id),
            "eggs": (count - hatched).max(0.0), "hatched": hatched, "cohorts": cohorts,
            "upkeep_leaf_per_s": if larva.foliage_yield > 0.0 {
                Some(larval_tissue * bw.core.maintenance_per_s / larva.foliage_yield)
            } else {
                None
            },
        }));
    }

    // Measure geometric access from each body as in larva_stand_goal; the records
    // expose the nearest and all in range without treating a flight as a successful lay.
    let wrap = world.wrap_m();
    let v = world.voxel_m;
    for adult in av.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)) {
        let mut nearest = None;
        let mut in_range = Vec::new();
        for &(stand, fullness, count) in &hosts {
            let target = ((f64::from(stand.site.x) + 0.5) * v, (f64::from(stand.site.z) + 0.5) * v);
            let (dx, dz) = wrap.delta((adult.pose.x, adult.pose.z), target);
            let d = dx.hypot(dz);
            if nearest.is_none_or(|(_, best)| d < best) {
                nearest = Some((stand.id, d));
            }
            if d <= flight.nest_search_m.max(0.0) {
                in_range.push(json!({
                    "id": stand.id, "distance_m": d, "fullness": fullness, "eggs_and_larvae": count,
                }));
            }
        }
        println!("{}", json!({
            "record": "bellwing", "path": path, "minute": minute, "id": adult.id,
            "pose_m": [adult.pose.x, adult.pose.y_m, adult.pose.z],
            "reserve": adult.reserve, "body": adult.body,
            "given": adult.reproduction.given, "hold_met": rule.hold_met(&adult.reproduction),
            "retry_ticks": adult.reproduction.retry_ticks,
            "clutch_wait_ticks": adult.reproduction.clutch_wait_ticks,
            "nearest_host_id_and_m": nearest, "hosts_in_range": in_range,
        }));
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let paths = std::env::args_os().skip(1).map(PathBuf::from).collect::<Vec<_>>();
    anyhow::ensure!(!paths.is_empty(), "pass a checkpoint or run/ckpt directory");
    for path in paths {
        for checkpoint in checkpoint_dirs(&path)? {
            read(&checkpoint)?;
        }
    }
    Ok(())
}
