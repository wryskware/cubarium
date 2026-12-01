//! Periodic route-water reads and staggered lineage masks can outlive the
//! terrain on which they were sampled. The world's bounded passage log lets
//! the loader rebuild those graphs in their original numbering.
use super::{RouteWater, route_ver};
use crate::{FaunaCore, Founder, RouteCache, RouteWaterCache};
use cubarium_voxel::VoxelView;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RouteHistory {
    revision: u64,
    read: Option<(u64, u64)>,
    epoch: u64,
    resolved: Option<(u64, u64)>,
    over: f64,
    cap: f64,
    wet: Vec<(u32, f64)>,
    chunk_max: Vec<f64>,
    lineages: Vec<Lineage>,
    shared: Option<Shared>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Lineage {
    founder: Founder,
    revision: u64,
    checked: (u64, u64),
    water_seen: Option<u64>,
    deep: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shared {
    revision: u64,
    asked: Vec<Founder>,
    // Each slot's earliest reusable revision includes the whole-build boundary.
    slots: Vec<(Founder, u64)>,
}

impl RouteHistory {
    pub(crate) fn capture(core: &FaunaCore) -> Option<Box<Self>> {
        if let Some(saved) = &core.saved_routes {
            return Some(saved.clone());
        }
        let sample = core.route_water.as_ref()?;
        let lineages = Founder::ALL.into_iter().filter_map(|founder| {
            let cache = core.pack_routes.get(&founder.index())?;
            Some(Lineage {
                founder, revision: cache.terrain_key.1, checked: cache.checked,
                water_seen: cache.water_seen, deep: cache.deep.clone(),
            })
        }).collect();
        let shared = core.route_l0.as_ref().and_then(|l| Some(Shared {
            revision: l.l0.key()?.1,
            asked: Founder::ALL.into_iter().filter(|f| l.asked & (1 << f.index()) != 0).collect(),
            slots: Founder::ALL.into_iter().filter_map(|f| {
                let slot = l.slots[f.index()]?;
                Some((f, l.l0.slot_revision(slot)))
            }).collect(),
        }));
        Some(Box::new(Self {
            revision: sample.key.1, read: sample.read, epoch: sample.epoch, resolved: core.route_resolved,
            over: sample.water.over, cap: sample.water.cap,
            wet: sample.water.wet.clone(), chunk_max: sample.water.chunk_max.clone(), lineages, shared,
        }))
    }

    pub(crate) fn restore(self, core: &mut FaunaCore, view: &VoxelView<'_>) {
        let Some((id, _)) = view.solid_cache_key() else { return };
        let mut water = view.with_route_terrain(self.revision, RouteWater::new);
        // On journal overflow the next query rebuilds the face list before
        // reading it, carrying forward only the epoch.
        if self.chunk_max.len() != water.chunk_max.len()
            || (self.revision == view.solid_version && self.wet.iter().any(|&(i, _)| i as usize >= water.faces.len())) {
            return;
        }
        water.wet = self.wet;
        water.chunk_max = self.chunk_max;
        water.over = self.over;
        water.cap = self.cap;
        let water = Arc::new(water);
        core.route_water = Some(RouteWaterCache { key: (id, self.revision), water: water.clone(),
            read: self.read, epoch: self.epoch });
        core.route_resolved = self.resolved;
        let mut lineages = self.lineages;
        lineages.sort_by_key(|l| l.revision);
        for lineage in lineages {
            // A lineage older than the journal may still be reusable: the shared
            // graph knows whether this particular lineage changed in the meantime.
            let shape_revision = self.shared.as_ref().and_then(|shared| {
                shared.slots.iter().find(|&&(f, since)| f == lineage.founder && since <= lineage.revision)
                    .map(|_| shared.revision)
            }).unwrap_or(lineage.revision);
            view.with_route_terrain(shape_revision, |prior| {
                let key = (id, shape_revision);
                if core.route_l0.as_ref().is_some_and(|l| l.l0.key() != Some(key)) {
                    core.route_l0 = None;
                }
                let mut terrain = core.walking_terrain_on_l0(prior, lineage.founder, key);
                terrain.bind(&water);
                let mut keep = vec![true; terrain.len()];
                for &i in &lineage.deep {
                    if let Some(walkable) = keep.get_mut(i as usize) { *walkable = false; }
                }
                let mut graph = terrain.graph(&keep);
                graph.stamp = Some(Arc::new(route_ver::Stamp::fresh(&mut core.route_versions,
                    view.config.width, view.config.depth)));
                core.route_stats.terrain_builds += 1;
                core.pack_routes.insert(lineage.founder.index(), RouteCache { terrain_key: (id, lineage.revision),
                    terrain: Arc::new(terrain), graph: Arc::new(graph), deep: lineage.deep,
                    checked: lineage.checked, water_seen: lineage.water_seen, shaped: None, prev: None });
            });
        }
        if let Some(shared) = self.shared {
            let key = (id, shared.revision);
            view.with_route_terrain(shared.revision, |prior| {
                if core.route_l0.as_ref().is_some_and(|l| l.l0.key() != Some(key)
                    || Founder::ALL.iter().any(|f| l.slots[f.index()].is_some()
                        && !shared.slots.iter().any(|(saved, _)| saved == f))) {
                    core.route_l0 = None;
                }
                let asked = shared.asked.iter().fold(0, |mask, f| mask | (1 << f.index()));
                for (founder, revision) in shared.slots {
                    core.sync_route_l0(prior, founder, key);
                    let l = core.route_l0.as_mut().expect("synced");
                    l.l0.restore_slot_revision(l.slots[founder.index()].expect("synced lineage"), revision);
                    l.asked = asked;
                }
            });
        }
    }
}
