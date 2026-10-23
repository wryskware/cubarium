//! **A new colony's ground** (COLONY-REACH-GATES): a colony's colonists are all set down on one
//! walking component of the colonist lineage's graph, so the stores, kills and dig banks the
//! colony is given lie where every colonist can walk.
//!
//! The component is the largest one among the faces near the colony's start site that fits the
//! whole colony (its faces spaced as asked, in the caller's order); when none near fits them
//! all, the world's largest. COLONY-STALLS found the old placements scattering one colony over
//! six components (seed 1: 758, 667, 2, 1985, 1985 and 35978 nodes).

use cubarium_voxel_fauna::{ComponentId, Founder, RouteGraph};
use cubarium_voxel_flora::Site;

use crate::Sim;

/// The ground [`choose`] picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground {
    pub component: ComponentId,
    /// Its node count.
    pub size: usize,
    /// Whether it was found near the start site with room for the whole colony (`false`: the
    /// world's largest, the fallback).
    pub near: bool,
}

impl Ground {
    /// Whether `site` is a node of this ground on `graph`.
    pub fn holds(&self, graph: &RouteGraph, site: Site) -> bool {
        graph.component_of(site) == Some(self.component)
    }
}

impl Sim {
    /// **The colonist lineage's walking graph as the world stands** (the graph the quicks and
    /// [`choose`] read): [`cubarium_voxel_fauna::FaunaConfig::walking_graph`] on the doors the
    /// lineage passes.
    pub fn colonist_walk(&self) -> RouteGraph {
        let view = self.world().view();
        let cfg = self.fauna().config();
        cfg.walking_graph(&cubarium_voxel_fauna::passage_view(&view, Founder::Colonist.passes_doors()), cfg.founder(Founder::Colonist))
    }
}

/// The faces of `faces` (in order) a colony would take on one component: each at least
/// `spacing_m` (the short way round the world `wrap`: x, and z on a torus; a bare `f64` is a
/// ring's x circumference) from those taken before it, at most `count`.
pub fn spaced(graph: &RouteGraph, faces: impl IntoIterator<Item = Site>, count: usize, spacing_m: f64, wrap: impl Into<cubarium_voxel::WrapM>) -> Vec<Site> {
    let wrap = wrap.into();
    let short = |d: f64, period: f64| {
        if period > 0.0 {
            let d = d.rem_euclid(period);
            d.min(period - d)
        } else {
            d
        }
    };
    let v = graph.voxel_m();
    let centre = |s: Site| ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
    let mut out: Vec<Site> = Vec::new();
    for s in faces {
        if out.len() >= count {
            break;
        }
        let (x, z) = centre(s);
        let clear = out.iter().all(|&t| {
            let (tx, tz) = centre(t);
            short(x - tx, wrap.x_m).hypot(short(z - tz, wrap.z_m)) >= spacing_m
        });
        if clear {
            out.push(s);
        }
    }
    out
}

/// **The colony's ground** (module note): among the components of the `near` faces (the start
/// site's, in the caller's order), the largest on which [`spaced`] finds `count` faces (ties: the
/// one met first in `near`); else the graph's largest component (ties: the lower id). `None`
/// only for a graph with no node.
pub fn choose(graph: &RouteGraph, near: &[Site], count: usize, spacing_m: f64, wrap: impl Into<cubarium_voxel::WrapM>) -> Option<Ground> {
    let wrap = wrap.into();
    let sizes = graph.sizes();
    let mut order: Vec<ComponentId> = Vec::new();
    for &s in near {
        if let Some(k) = graph.component_of(s)
            && !order.contains(&k)
        {
            order.push(k);
        }
    }
    let mut best: Option<Ground> = None;
    for k in order {
        let size = sizes.get(&k).copied().unwrap_or(0);
        if best.is_some_and(|b| b.size >= size) {
            continue;
        }
        let on = near.iter().copied().filter(|&s| graph.component_of(s) == Some(k));
        if spaced(graph, on, count, spacing_m, wrap).len() >= count {
            best = Some(Ground { component: k, size, near: true });
        }
    }
    best.or_else(|| {
        sizes
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(&component, &size)| Ground { component, size, near: false })
    })
}
