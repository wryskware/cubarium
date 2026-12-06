//! **Life on changed terrain** (map editor checkpoint 3, contract §2.3): which plants,
//! animals, eggs, cover and dens a brush step's committed cells touch. Read-only; the session
//! removes or carries what it finds through MAP-HAND's seam.
use cubarium_voxel::{CellChange, World};
use cubarium_voxel_fauna::{Fauna, MobilityMode, body_of};
use cubarium_voxel_flora::{Flora, Site};
use rustc_hash::{FxHashMap, FxHashSet};

/// A thing in the running layers, by its runtime identity.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeRef {
    Stand(u64),
    Animal(u64),
    Clutch(Site),
    Cover(Site),
    /// A remembered den, by the animal's id. A brush never removes it (contract §2.3).
    Den(u64),
}

/// **The life `changed` touches** (contract §2.3). A thing standing on support `Site s` is hit
/// when any changed cell in its column lies in `s.y ..= s.y + h`: `h` is 1 for plants, cover,
/// eggs and dens, and the body's headroom in voxels for a body. A flyer aloft is hit only
/// when its cell is now solid. Life in a cave under the changed cells is not hit, because its
/// cells did not change. Each thing once, in the order stands, cover, clutches, animals, dens.
pub fn life_on_cells(world: &World, flora: &Flora, fauna: &Fauna, changed: &[CellChange]) -> Vec<RuntimeRef> {
    let mut out = Vec::new();
    if changed.is_empty() {
        return out;
    }
    let c = world.config();
    // Each changed column's changed rows.
    let mut rows: FxHashMap<(u32, u32), Vec<u32>> = FxHashMap::default();
    for ch in changed {
        let (x, y, z) = c.coords(ch.cell as usize);
        rows.entry((x, z)).or_default().push(y);
    }
    let hit = |s: Site, h: u32| {
        rows.get(&(s.x, s.z)).is_some_and(|ys| ys.iter().any(|&y| y >= s.y && y <= s.y.saturating_add(h)))
    };
    let flv = flora.view();
    for s in flv.stands {
        if hit(s.site, 1) {
            out.push(RuntimeRef::Stand(s.id));
        }
    }
    let mut cover: FxHashSet<Site> = FxHashSet::default();
    for cell in flv.field.sorted() {
        if hit(cell.site, 1) && cover.insert(cell.site) {
            out.push(RuntimeRef::Cover(cell.site));
        }
    }
    let fv = fauna.view();
    let mut clutches: FxHashSet<Site> = FxHashSet::default();
    for cl in fv.clutches {
        if hit(cl.site, 1) && clutches.insert(cl.site) {
            out.push(RuntimeRef::Clutch(cl.site));
        }
    }
    let voxel_m = c.voxel_m;
    let view = world.view();
    for a in fv.animals {
        let aloft = matches!(a.mobility.mode, MobilityMode::Fly | MobilityMode::Glide);
        let struck = if aloft {
            let cell = |m: f64| (m / voxel_m).floor();
            let (x, y, z) = (cell(a.pose.x), cell(a.pose.y_m), cell(a.pose.z));
            y >= 0.0
                && y < f64::from(c.height)
                && c.index_at(x as i64, y as u32, z as i64).is_some_and(|i| view.material[i].is_solid())
        } else {
            let h = body_of(fv.config, a).map_or(1, |b| b.headroom_voxels(voxel_m));
            hit(a.site, h)
        };
        if struck {
            out.push(RuntimeRef::Animal(a.id));
        }
    }
    for a in fv.animals {
        if fauna.den_of(a.id).is_some_and(|den| hit(den, 1)) {
            out.push(RuntimeRef::Den(a.id));
        }
    }
    out
}

#[cfg(test)]
#[path = "terrain_life_tests.rs"]
mod tests;
