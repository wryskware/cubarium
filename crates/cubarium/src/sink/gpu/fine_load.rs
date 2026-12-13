//! CPU assets for the first fine pass. Live worlds can read them while the
//! renderer opens. The presenter still installs the whole set on first use.

use std::time::Instant;

use anyhow::Result;
use cubarium_voxel_flora::Species;

use crate::voxel::{FineConfig, VoxelConfig, drone, fine, fine_plants};

pub(super) struct FineAssets {
    pub rigs: Vec<fine::RigLoad>,
    pub drone: Result<drone::Drone>,
    pub source: fine_plants::Source,
    pub plants: Vec<(Species, Result<()>)>,
}

impl FineAssets {
    pub fn read(config: &FineConfig, voxel_m: f64, emission: bool) -> Box<Self> {
        let start = Instant::now();
        let rigs = fine::read_rigs(config, voxel_m);
        let rigs_done = Instant::now();
        let drone = drone::load(&config.drone_dir, voxel_m as f32);
        let drone_done = Instant::now();
        let source = fine_plants::Source::new(&config.plants_dir, voxel_m, emission);
        let plants = fine_plants::species_of(config).into_iter().map(|s| (s, source.has(s))).collect();
        crate::sink::gpu::pack_timer::render_timing(format_args!(
            "fine assets: rigs {:.0} ms, drone {:.0} ms, plant packs {:.0} ms",
            (rigs_done - start).as_secs_f64() * 1e3,
            (drone_done - rigs_done).as_secs_f64() * 1e3,
            drone_done.elapsed().as_secs_f64() * 1e3,
        ));
        Box::new(Self { rigs, drone, source, plants })
    }
}

/// The live hook already owns the feed pool. Its first world lists come
/// after open, so one worker can load the assets now. Keep the GPU calls
/// on the opening thread and join the read even if opening fails.
pub(super) fn beside_open<R>(cfg: &VoxelConfig, live: bool, open: impl FnOnce() -> R) -> (R, Option<Box<FineAssets>>) {
    let fine = &cfg.render.fine;
    if !live || !fine.enabled {
        return (open(), None);
    }
    let mut assets = None;
    let sink = super::feed::shared_pool().in_place_scope(|scope| {
        scope.spawn(|_| assets = Some(FineAssets::read(fine, cfg.sim.world.voxel_m, cfg.light.emission)));
        open()
    });
    (sink, assets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::{BellwingPerch, FineRig};

    #[test]
    fn previews_and_disabled_live_worlds_skip_fine_assets() {
        let mut cfg = VoxelConfig::default();
        for (live, enabled) in [(false, true), (true, false)] {
            cfg.render.fine.enabled = enabled;
            let (result, assets) = beside_open(&cfg, live, || 42);
            assert_eq!(result, 42);
            assert!(assets.is_none());
        }
    }

    #[test]
    fn first_use_keeps_prepared_body_order_and_applies_the_current_perch() {
        let dir = std::env::temp_dir().join(format!("cubarium-fine-open-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let missing = dir.join("missing");
        let entry = FineRig { dir: dir.clone(), per_world: 4, levels: 2, ..FineRig::default() };
        let mut cfg = VoxelConfig::default();
        cfg.sim.world.voxel_m = 0.125;
        cfg.render.fine = FineConfig {
            enabled: true,
            bellwing_perch: BellwingPerch::Folded,
            rigs: std::collections::BTreeMap::from([
                ("frondgrazer".into(), FineRig { bodies: vec![missing.clone(), dir.clone()], ..entry.clone() }),
                ("bellwing".into(), entry),
            ]),
            drone_dir: missing.clone(),
            plants_dir: missing,
            plants: vec!["bloomcrown".into()],
            ..Default::default()
        };
        let (opened_on, assets) = beside_open(&cfg, true, || std::thread::current().id());
        // No file may be needed again to install the models. The cylinder
        // lacks a fold clip, so choosing hover now must still work.
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(opened_on, std::thread::current().id());
        cfg.render.fine.bellwing_perch = BellwingPerch::Hover;
        let assets = assets.unwrap();
        assert!(assets.drone.is_err());
        assert_eq!(assets.plants.len(), 1);
        assert!(assets.plants[0].1.is_err());
        let loaded = fine::finish_rigs(assets.rigs, &cfg.render.fine);
        assert_eq!(loaded.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
            ["bellwing", "frondgrazer", "frondgrazer", "frondgrazer"]);
        assert_eq!(loaded[0].1.as_ref().unwrap().clips.perch, None);
        assert_eq!(loaded[1].1.as_ref().unwrap().body, Some((0, 3)));
        let error = loaded[2].1.as_ref().err().unwrap();
        assert!(format!("{error:#}").contains("missing"));
        assert_eq!(loaded[3].1.as_ref().unwrap().body, Some((2, 3)));
    }
}
