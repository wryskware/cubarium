//! Closed-torus depression hierarchy. Physical heights are never priority-filled.
//! Leaves partition the catchments; merge nodes record their first communicating
//! saddle. Storage is finite below that saddle, then excess belongs to the parent.
use cubarium_rules::wrap::Wrap;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BinaryHeap},
};

#[derive(Clone, Debug)]
pub struct VolumeCurve {
    floors: Vec<f64>,
    prefix: Vec<f64>,
    area_m2: f64,
}
impl VolumeCurve {
    fn new(mut floors: Vec<f64>, area_m2: f64) -> Self {
        floors.sort_by(f64::total_cmp);
        let mut prefix = vec![0.0];
        for h in &floors {
            prefix.push(prefix.last().copied().unwrap() + h);
        }
        Self {
            floors,
            prefix,
            area_m2,
        }
    }
    pub fn volume_m3(&self, level_m: f64) -> f64 {
        let n = self.floors.partition_point(|h| *h < level_m);
        (n as f64 * level_m - self.prefix[n]).max(0.0) * self.area_m2
    }
}
#[derive(Clone, Debug)]
pub struct Basin {
    pub minimum: usize,
    pub floor_m: f64,
    /// First saddle connecting this node to its sibling; infinity for the terminal root.
    pub spill_m: f64,
    pub spill_edge: Option<[usize; 2]>,
    pub parent: Option<usize>,
    pub children: Option<[usize; 2]>,
    curve: Option<VolumeCurve>,
}
#[derive(Clone, Debug)]
pub struct Hierarchy {
    /// Leaf basin id for every column (also above the spill, as catchment attribution).
    pub labels: Vec<usize>,
    pub basins: Vec<Basin>,
    pub root: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Retained {
    pub level_m: f64,
    pub stored_m3: f64,
    pub overflow_m3: f64,
    pub merge_into: Option<usize>,
}
impl Hierarchy {
    pub fn volume_m3(&self, basin: usize, level: f64) -> f64 {
        let mut todo = vec![basin];
        let mut total = 0.0;
        while let Some(i) = todo.pop() {
            let b = &self.basins[i];
            if let Some(c) = b.children {
                todo.extend(c);
            } else {
                total += b.curve.as_ref().unwrap().volume_m3(level);
            }
        }
        total
    }
    /// Storage only; geological rain is never injected into live water. A caller must
    /// retain overflow in the sibling/parent until both children reach their merge level.
    pub fn retain(&self, basin: usize, volume: f64, ceiling_m: f64) -> Retained {
        let b = &self.basins[basin];
        let ceiling = ceiling_m.min(b.spill_m).max(b.floor_m);
        let capacity = self.volume_m3(basin, ceiling);
        let stored = volume.max(0.0).min(capacity);
        let (mut lo, mut hi) = (b.floor_m, ceiling);
        for _ in 0..56 {
            let mid = (lo + hi) * 0.5;
            if self.volume_m3(basin, mid) < stored {
                lo = mid
            } else {
                hi = mid
            }
        }
        Retained {
            level_m: (lo + hi) * 0.5,
            stored_m3: stored,
            overflow_m3: (volume - stored).max(0.0),
            merge_into: b.parent,
        }
    }
}
fn root(parent: &mut [usize], mut i: usize) -> usize {
    let mut r = i;
    while parent[r] != r {
        r = parent[r];
    }
    while parent[i] != i {
        let next = parent[i];
        parent[i] = r;
        i = next;
    }
    r
}

/// Watershed labels followed by a minimum-saddle Kruskal merge tree. Equal heights use
/// index only to break flat ties; zero-capacity leaves are harmless and retain no water.
pub fn analyze(surface: &[f64], wrap: Wrap, cell_m: f64) -> Hierarchy {
    analyze_at(surface, wrap, cell_m, [0, 0])
}

/// Tie order follows recipe coordinates, so translating a flat does not change its route.
pub fn analyze_at(surface: &[f64], wrap: Wrap, cell_m: f64, origin: [i64; 2]) -> Hierarchy {
    assert!(!surface.is_empty() && surface.len() == wrap.columns());
    let n = surface.len();
    let rank = ranks(wrap, origin);
    let mut order: Vec<_> = (0..n).collect();
    order.sort_by(|&a, &b| {
        surface[a]
            .total_cmp(&surface[b])
            .then(rank[a].cmp(&rank[b]))
    });
    let mut labels = vec![usize::MAX; n];
    let mut basins = Vec::new();
    let mut floors: Vec<Vec<f64>> = Vec::new();
    for &i in &order {
        let down = wrap
            .neighbours4(i)
            .into_iter()
            .filter(|&j| {
                j < n
                    && (surface[j] < surface[i] || (surface[j] == surface[i] && rank[j] < rank[i]))
            })
            .min_by(|&a, &b| {
                surface[a]
                    .total_cmp(&surface[b])
                    .then(rank[a].cmp(&rank[b]))
            });
        labels[i] = if let Some(j) = down {
            labels[j]
        } else {
            let k = basins.len();
            basins.push(Basin {
                minimum: i,
                floor_m: surface[i],
                spill_m: f64::INFINITY,
                spill_edge: None,
                parent: None,
                children: None,
                curve: None,
            });
            floors.push(Vec::new());
            k
        };
        floors[labels[i]].push(surface[i]);
    }
    for (b, f) in basins.iter_mut().zip(floors) {
        b.curve = Some(VolumeCurve::new(f, cell_m * cell_m));
    }
    let mut boundaries: BTreeMap<(usize, usize), (f64, [usize; 2])> = BTreeMap::new();
    for i in 0..n {
        for j in wrap.neighbours4(i) {
            if j >= n || labels[i] == labels[j] {
                continue;
            }
            let (a, b) = (labels[i].min(labels[j]), labels[i].max(labels[j]));
            let h = surface[i].max(surface[j]);
            let e = boundaries.entry((a, b)).or_insert((h, [i, j]));
            if h < e.0 {
                *e = (h, [i, j]);
            }
        }
    }
    let mut edges: Vec<_> = boundaries.into_iter().collect();
    edges.sort_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.0.cmp(&b.0)));
    let leaves = basins.len();
    let mut parent: Vec<_> = (0..leaves).collect();
    let mut component: Vec<_> = (0..leaves).collect();
    for ((a, b), (h, edge)) in edges {
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        if a == b {
            continue;
        }
        let (ca, cb) = (component[a], component[b]);
        let k = basins.len();
        let lower = if basins[ca].floor_m <= basins[cb].floor_m {
            ca
        } else {
            cb
        };
        basins.push(Basin {
            minimum: basins[lower].minimum,
            floor_m: basins[lower].floor_m,
            spill_m: f64::INFINITY,
            spill_edge: None,
            parent: None,
            children: Some([ca, cb]),
            curve: None,
        });
        for child in [ca, cb] {
            basins[child].parent = Some(k);
            basins[child].spill_m = h;
            basins[child].spill_edge = Some(edge);
        }
        parent[b] = a;
        component[a] = k;
    }
    let r = root(&mut parent, 0);
    Hierarchy {
        labels,
        basins,
        root: component[r],
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    height: f64,
    index: usize,
    rank: usize,
}
impl PartialEq for Entry {
    fn eq(&self, o: &Self) -> bool {
        self.height == o.height && self.rank == o.rank
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Entry {
    fn cmp(&self, o: &Self) -> Ordering {
        o.height
            .total_cmp(&self.height)
            .then(o.rank.cmp(&self.rank))
    }
}

/// Derived routing surface, rooted at the chosen principal basin; never overwrites terrain.
/// Every receiver precedes its child, so even flats route without cycles on the torus.
pub fn routing(surface: &[f64], wrap: Wrap, terminal: usize) -> (Vec<f64>, Vec<usize>) {
    routing_at(surface, wrap, terminal, [0, 0])
}

pub fn routing_at(
    surface: &[f64],
    wrap: Wrap,
    terminal: usize,
    origin: [i64; 2],
) -> (Vec<f64>, Vec<usize>) {
    let n = surface.len();
    let rank = ranks(wrap, origin);
    let mut level = vec![f64::INFINITY; n];
    let mut receiver = vec![usize::MAX; n];
    let mut seen = vec![false; n];
    let mut heap = BinaryHeap::new();
    level[terminal] = surface[terminal];
    seen[terminal] = true;
    heap.push(Entry {
        height: level[terminal],
        index: terminal,
        rank: rank[terminal],
    });
    while let Some(e) = heap.pop() {
        for j in wrap.neighbours4(e.index) {
            if j < n && !seen[j] {
                seen[j] = true;
                level[j] = surface[j].max(e.height);
                receiver[j] = e.index;
                heap.push(Entry {
                    height: level[j],
                    index: j,
                    rank: rank[j],
                });
            }
        }
    }
    (level, receiver)
}

/// The connected open footprint below a level, rooted in one bowl. Other low bowls
/// stay separate unless their actual spill is submerged.
pub fn footprint(surface: &[f64], wrap: Wrap, start: usize, level: f64) -> Vec<bool> {
    let mut seen = vec![false; surface.len()];
    let mut stack = vec![];
    if surface[start] < level {
        seen[start] = true;
        stack.push(start);
    }
    while let Some(i) = stack.pop() {
        for j in wrap.neighbours4(i) {
            if j < surface.len() && !seen[j] && surface[j] < level {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    seen
}

fn ranks(wrap: Wrap, origin: [i64; 2]) -> Vec<usize> {
    (0..wrap.columns())
        .map(|i| {
            let (x, z) = wrap
                .col(
                    (i % wrap.width as usize) as i64 - origin[0],
                    (i / wrap.width as usize) as i64 - origin[1],
                )
                .unwrap();
            z as usize * wrap.width as usize + x as usize
        })
        .collect()
}
