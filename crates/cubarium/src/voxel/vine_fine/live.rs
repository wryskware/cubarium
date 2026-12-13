//! Read-only input to a brick bake. The pack thread compares the same storage slots as
//! the plain stamp. A posted picture shares untouched buckets with the preceding picture.
use super::{Cell, HALO, Input, Layer, Look, Paint, Wall};
use cubarium_voxel::{Config, VoxelView};
use cubarium_voxel_flora::{Face, FloraView};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const SIDE: i32 = 8;
/// How far from the brick a bunch checks the leaf surface in `paint_brick`.
const BUNCH_LEAF_REACH: i32 = 2;
/// Leafiness alone changes only quarters. In `growth::clumps` the face's own
/// strands hang at most two cells down, and an edge or step neighbour one cell
/// away reads this leafiness only for columns within one cell of that neighbour.
/// A bevel can read one further cell, including under a bunch. Stems, winners
/// and ownership stay put. The stamps of both the face and its neighbours are
/// keyed by their support bricks, which are inside this radius too.
const LEAF_HALO: i32 = 2 + 1 + BUNCH_LEAF_REACH;
/// Cover records from which [`Publisher::update_on`] compares on its pool, in chunks of a
/// quarter of this (small under test, so the tests reach the pooled walk).
const PAR_ROWS: usize = if cfg!(test) { 8 } else { 16_384 };
pub const CLUSTER_BRICKS: i32 = 8;
type Bucket = BTreeMap<Face, (usize, Input)>;

/// Sparse, shared 4×4×4 pages. A snapshot shares even the directory until a write,
/// then copies page handles and at most 64 entries per touched page. The hot paths
/// look up one brick at a time. A whole enumeration still returns brick order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BrickMap<T>(Arc<FxHashMap<Cell, Arc<FxHashMap<Cell, T>>>>);

fn page(b: Cell) -> Cell {
    b.map(|v| v.div_euclid(4))
}

impl<T> BrickMap<T> {
    pub fn get(&self, b: &Cell) -> Option<&T> {
        self.0.get(&page(*b))?.get(b)
    }

    pub fn contains_key(&self, b: &Cell) -> bool {
        self.get(b).is_some()
    }

    pub fn keys(&self) -> impl Iterator<Item = &Cell> {
        self.into_iter().map(|(b, _)| b)
    }
}

impl<T> std::ops::Index<&Cell> for BrickMap<T> {
    type Output = T;
    fn index(&self, b: &Cell) -> &T {
        self.get(b).expect("missing brick")
    }
}

impl<'a, T> IntoIterator for &'a BrickMap<T> {
    type Item = (&'a Cell, &'a T);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        let mut rows: Vec<_> = self.0.values().flat_map(|p| p.iter()).collect();
        rows.sort_unstable_by_key(|&(b, _)| *b);
        rows.into_iter()
    }
}

impl<T: Clone> BrickMap<T> {
    fn entry(&mut self, b: Cell) -> std::collections::hash_map::Entry<'_, Cell, T> {
        Arc::make_mut(Arc::make_mut(&mut self.0).entry(page(b)).or_default()).entry(b)
    }

    fn get_mut(&mut self, b: &Cell) -> Option<&mut T> {
        let p = Arc::make_mut(&mut self.0).get_mut(&page(*b))?;
        Arc::make_mut(p).get_mut(b)
    }

    fn remove(&mut self, b: &Cell) -> Option<T> {
        self.get(b)?;
        let pages = Arc::make_mut(&mut self.0);
        let p = Arc::make_mut(pages.get_mut(&page(*b)).unwrap());
        let old = p.remove(b);
        if p.is_empty() {
            pages.remove(&page(*b));
        }
        old
    }
}

/// Only additions and removals copy a cluster's ordered brick list.
#[derive(Clone, Default)]
pub struct Cluster(Arc<BTreeSet<Cell>>);

impl<'a> IntoIterator for &'a Cluster {
    type Item = &'a Cell;
    type IntoIter = std::collections::btree_set::Iter<'a, Cell>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A rock edit detaches one 4 KiB page of the solid bitset.
const WORDS: usize = 512;
#[derive(Clone, Default)]
struct Solid(Arc<Vec<Arc<[u64]>>>);

impl Solid {
    fn from_bits(bits: &[u64]) -> Self {
        Self(Arc::new(bits.chunks(WORDS).map(Arc::from).collect()))
    }

    fn flip(&mut self, i: usize) {
        let word = i / 64;
        let p = &mut Arc::make_mut(&mut self.0)[word / WORDS];
        Arc::make_mut(p)[word % WORDS] ^= 1 << (i % 64);
    }
}

impl std::ops::Index<usize> for Solid {
    type Output = u64;
    fn index(&self, word: usize) -> &u64 {
        &self.0[word / WORDS][word % WORDS]
    }
}

#[derive(Clone)]
pub struct Source {
    pub config: Config,
    /// VINE-VARY: the look the bricks are baked with (its drift from `[render.vine]`).
    pub look: Arc<Look>,
    pub(super) world_id: Arc<()>,
    /// Only bricks within reach of cover. Revisions include neighbouring inputs and rock.
    pub bricks: BrickMap<u64>,
    pub clusters: Arc<BTreeMap<Cell, Cluster>>,
    /// Revision of the last addition, removal or ownership transfer in the halo.
    pub(super) membership: BrickMap<u64>,
    faces: BrickMap<Arc<Bucket>>,
    solid: Solid,
    /// VINE-PICK: the publisher's revision when a brick last changed here (0: never
    /// published, as a fixture), and the bricks each of the last [`CHANGE_LOG`] such
    /// revisions changed (their revision, membership or presence), oldest first: a reader
    /// holding an older source learns what changed without comparing every brick.
    pub(super) revision: u64,
    pub(super) changes: std::collections::VecDeque<(u64, Arc<Vec<Cell>>)>,
}

/// VINE-PICK: the revisions of changed bricks a source remembers ([`Source::changes`]).
const CHANGE_LOG: usize = 32;

#[derive(Default)]
pub struct Publisher {
    /// VINE-VARY: the look a new source bakes with ([`Source::look`]).
    pub look: Arc<Look>,
    slots: Vec<Input>,
    revision: u64,
    pub source: Option<Arc<Source>>,
}

fn brick(p: Cell) -> Cell {
    p.map(|v| v.div_euclid(SIDE))
}
fn rock(f: Face) -> Cell {
    [f.x as i32, f.y as i32, f.z as i32]
}

/// Enumerate intersecting bricks on canonical intervals, including partial last bricks.
fn region(c: &Config, lo: Cell, hi: Cell, mut visit: impl FnMut(Cell)) {
    let axis = |a: usize, n: u32, wraps: bool| {
        let mut out = Vec::with_capacity(4);
        let mut v = lo[a];
        while v <= hi[a] {
            let w = if wraps { v.rem_euclid(n as i32) } else { v };
            if (0..n as i32).contains(&w) {
                let b = w / SIDE;
                if !out.contains(&b) {
                    out.push(b);
                }
                v += (SIDE - w % SIDE).min(n as i32 - w);
            } else if w < 0 {
                v = 0;
            } else {
                break;
            }
        }
        out
    };
    let xs = axis(0, c.width, true);
    let ys = axis(1, c.height, false);
    let zs = axis(2, c.depth, c.topology.wraps_z());
    for &x in &xs {
        for &y in &ys {
            for &z in &zs {
                visit([x, y, z]);
            }
        }
    }
}

/// Distance from a rock voxel to an output brick, across the closest world seam.
fn reach(cfg: &Config, b: Cell, p: Cell) -> i32 {
    let axis = |a: usize, period: i32| {
        let lo = b[a] * SIDE;
        let hi = (lo + SIDE).min([cfg.width, cfg.height, cfg.depth][a] as i32) - 1;
        let gap = |v: i32| (lo - v).max(v - hi).max(0);
        if period > 0 {
            gap(p[a]).min(gap(p[a] - period)).min(gap(p[a] + period))
        } else {
            gap(p[a])
        }
    };
    axis(0, cfg.width as i32).max(axis(1, 0)).max(axis(
        2,
        if cfg.topology.wraps_z() {
            cfg.depth as i32
        } else {
            0
        },
    ))
}

/// Conservative extent of stalks, strands, domes, and stair connectors relative
/// to their support. Extra cells include contributors to bevel and spur sampling.
fn might_paint(c: &Config, b: Cell, f: Face, pad: i32) -> bool {
    let p = rock(f);
    let (_, _, normal, sign) = super::axis(f.dir);
    let mut low = [-1, -3, -1];
    let mut high = [1; 3];
    low[normal] = if sign < 0 { -3 } else { 0 };
    high[normal] = if sign > 0 { 2 } else { 0 };
    let dims = [c.width as i32, c.height as i32, c.depth as i32];
    (0..3).all(|a| {
        let start = b[a] * SIDE;
        let end = (start + SIDE).min(dims[a]) - 1;
        let overlaps = |x| x + high[a] + pad >= start && x + low[a] - pad <= end;
        overlaps(p[a]) || ((a == 0 || (a == 2 && c.topology.wraps_z())) &&
            (overlaps(p[a] - dims[a]) || overlaps(p[a] + dims[a])))
    })
}

impl Publisher {
    /// VINE-VARY: a publisher whose sources bake with `look`.
    pub fn with_look(look: Look) -> Self {
        Self { look: Arc::new(look), ..Self::default() }
    }

    pub fn forget(&mut self) {
        self.source = None;
        self.slots.clear();
    }

    pub fn update(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        same_cover: bool,
        whole: bool,
        material: &[u32],
    ) {
        self.update_on(view, flora, same_cover, whole, material, None, None);
    }

    /// [`Publisher::update`] reading only the cover slots `drawn` names, when it names every
    /// slot whose draw input may differ from the cover this publisher read last (ascending;
    /// a render picture's [`cubarium_voxel_flora::Cover::drawn_since`]); slots past those
    /// held are read too. Without it, the cover's records are compared on `pool` in slot
    /// chunks (PACK-MARKS: a live cover holds a few hundred thousand records and a version
    /// moves a few hundred). The chunks only read; their changes are applied afterwards in
    /// slot order, so the source is the same whatever the pool and its thread count.
    #[allow(clippy::too_many_arguments)]
    pub fn update_on(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        same_cover: bool,
        whole: bool,
        material: &[u32],
        pool: Option<&rayon::ThreadPool>,
        drawn: Option<&[u32]>,
    ) {
        if self.source.is_none() && flora.cover.face_count() == 0 {
            return;
        }
        if self.source.is_some() && same_cover && !whole && material.is_empty() {
            return;
        }
        let cfg = view.config;
        let first = self.source.is_none();
        let source = self.source.get_or_insert_with(|| {
            Arc::new(Source {
                config: cfg.clone(),
                look: self.look.clone(),
                world_id: Arc::new(()),
                bricks: Default::default(),
                clusters: Default::default(),
                membership: Default::default(),
                faces: Default::default(),
                solid: Default::default(),
                revision: 0,
                changes: Default::default(),
            })
        });
        let mut changed = FxHashSet::default();
        let mut membership = FxHashSet::default();
        let mark = |changed: &mut FxHashSet<Cell>, p: Cell, radius: i32| {
            region(cfg, p.map(|v| v - radius), p.map(|v| v + radius), |b| {
                changed.insert(b);
            });
        };
        if first || !same_cover {
            let cover = flora.cover;
            // A fresh decode has records and an index, but the simulation hasn't walked its
            // trees. Restore on a private copy just for that publication.
            let cold = cover.face_count() > 0
                && cover
                    .runner_draws()
                    .all(|(_, p)| p.is_none_or(|(_, d)| d == u32::MAX));
            let input_of = |mut draw: cubarium_voxel_flora::FaceDraw, parent, distance| {
                draw.leafiness = if draw.dormant {
                    0.
                } else {
                    draw.leafiness.min(Look::default().full_at)
                };
                Input {
                    draw,
                    parent,
                    distance,
                    lip_root: cover
                        .vine(draw.owner)
                        .is_some_and(|v| draw.face.y <= v.root.y),
                }
            };
            // The slots whose input moved, ascending (every slot past the held ones moved).
            let slots = &self.slots;
            let (len, moved): (usize, Vec<(usize, Input)>) = if cold {
                let restored = cover.restored_runner_draws(cfg, flora.config);
                let moved = restored
                    .iter()
                    .enumerate()
                    .map(|(i, &(d, p, n))| (i, input_of(d, p, n)))
                    .filter(|&(i, input)| slots.get(i) != Some(&input))
                    .collect();
                (restored.len(), moved)
            } else {
                let n = cover.face_count();
                let chunk = |r: std::ops::Range<usize>| -> Vec<(usize, Input)> {
                    cover
                        .runner_draws_in(r)
                        .map(|(i, d, path)| {
                            let (p, dist) = path.unwrap_or((None, u32::MAX));
                            (i, input_of(d, p, dist))
                        })
                        .filter(|&(i, input)| slots.get(i) != Some(&input))
                        .collect()
                };
                let moved = match (drawn, pool) {
                    // PACK-MARKS: the listed slots and the new ones, ascending.
                    (Some(drawn), _) if !first => {
                        let held = slots.len().min(n);
                        drawn
                            .iter()
                            .map(|&s| s as usize)
                            .take_while(|&s| s < held)
                            .chain(held..n)
                            .flat_map(|s| chunk(s..s + 1))
                            .collect()
                    }
                    (_, Some(pool)) if n >= PAR_ROWS => {
                        use rayon::prelude::*;
                        let parts: Vec<Vec<(usize, Input)>> = pool.install(|| {
                            (0..n.div_ceil(PAR_ROWS / 4))
                                .into_par_iter()
                                .map(|k| chunk(k * (PAR_ROWS / 4)..((k + 1) * (PAR_ROWS / 4)).min(n)))
                                .collect()
                        });
                        parts.concat()
                    }
                    _ => chunk(0..n),
                };
                (n, moved)
            };
            let mut removed = FxHashMap::default();
            let mut writes = Vec::with_capacity(moved.len());
            for (i, input) in moved {
                if let Some(old) = self.slots.get(i).copied() {
                    removed.insert(old.draw.face, old);
                    self.slots[i] = input;
                } else {
                    debug_assert_eq!(i, self.slots.len(), "slots past the held ones arrive in order");
                    self.slots.push(input);
                }
                writes.push((i, input));
            }
            while self.slots.len() > len {
                let old = self.slots.pop().unwrap();
                removed.insert(old.draw.face, old);
            }
            for (i, input) in writes {
                let f = input.draw.face;
                let p = rock(f);
                let old = removed.remove(&f);
                if !first && old.is_none_or(|r| r.draw.owner != input.draw.owner) {
                    mark(&mut membership, p, HALO);
                }
                if old != Some(input) {
                    let leaves_only = old.is_some_and(|mut r| {
                        r.draw.leafiness = input.draw.leafiness;
                        r == input
                    });
                    mark(&mut changed, p, if leaves_only { LEAF_HALO } else { HALO });
                }
                // Swap removal can move an unchanged face to a new storage slot. Each
                // direction has its own plain priority and a front has at most one face
                // of a given direction. Updating its tie breaker needs no geometry bake.
                let s = Arc::make_mut(source);
                Arc::make_mut(s.faces.entry(brick(p)).or_default()).insert(f, (i, input));
            }
            for f in removed.into_keys() {
                let p = rock(f);
                let b = brick(p);
                let s = Arc::make_mut(source);
                let bucket = Arc::make_mut(s.faces.get_mut(&b).unwrap());
                bucket.remove(&f);
                if bucket.is_empty() {
                    s.faces.remove(&b);
                }
                mark(&mut changed, p, HALO);
                mark(&mut membership, p, HALO);
            }
        }
        if first || whole {
            let mut bits = vec![0u64; view.material.len().div_ceil(64)];
            for (i, m) in view.material.iter().enumerate() {
                bits[i / 64] |= u64::from(m.is_solid()) << (i % 64);
            }
            if !first {
                for (word, &new) in bits.iter().enumerate() {
                    let mut diff = source.solid[word] ^ new;
                    while diff != 0 {
                        let i = word * 64 + diff.trailing_zeros() as usize;
                        let plane = i / cfg.width as usize;
                        mark(
                            &mut changed,
                            [
                                (i % cfg.width as usize) as i32,
                                (plane / cfg.depth as usize) as i32,
                                (plane % cfg.depth as usize) as i32,
                            ],
                            HALO,
                        );
                        diff &= diff - 1;
                    }
                }
            }
            Arc::make_mut(source).solid = Solid::from_bits(&bits);
        } else {
            for &t in material {
                let p = [
                    (t % cfg.width) as i32,
                    ((t / cfg.width) % cfg.height) as i32,
                    (t / cfg.width / cfg.height) as i32,
                ];
                let i = cfg.index(p[0] as i64, p[1] as u32, p[2] as u32);
                let mask = 1u64 << (i % 64);
                if (source.solid[i / 64] & mask != 0) != view.material[i].is_solid() {
                    Arc::make_mut(source).solid.flip(i);
                    mark(&mut changed, p, HALO);
                }
            }
        }
        if !changed.is_empty() {
            self.revision += 1;
            let s = Arc::make_mut(source);
            s.revision = self.revision;
            if s.changes.len() == CHANGE_LOG {
                s.changes.pop_front();
            }
            s.changes.push_back((self.revision, Arc::new(changed.iter().copied().collect())));
            for b in changed {
                // Brick presence depends only on the positions of support faces. A
                // change in leafiness, paths or rock still revises geometry, but cannot
                // move a face into or out of reach. Avoid walking its halo again.
                if !first && !membership.contains(&b) {
                    if let Some(revision) = s.bricks.get_mut(&b) {
                        *revision = self.revision;
                    }
                    continue;
                }
                let lo = b.map(|v| v * SIDE);
                let mut near = false;
                region(
                    cfg,
                    lo.map(|v| v - HALO),
                    lo.map(|v| v + SIDE - 1 + HALO),
                    |n| {
                        if !near {
                            near = s.faces.get(&n).is_some_and(|bucket| {
                                bucket
                                    .values()
                                    .any(|(_, r)| reach(cfg, b, rock(r.draw.face)) <= 3)
                            });
                        }
                    },
                );
                if !near {
                    s.membership.remove(&b);
                } else if membership.contains(&b) {
                    *s.membership.entry(b).or_default() = self.revision;
                }
                s.set_brick(b, near.then_some(self.revision));
            }
        }
    }
}
/// Occupancy for one brick at one resolution. The finest row fits a word.
struct Rows {
    side: i32,
    bits: Vec<u64>,
}

impl Rows {
    fn new(side: i32) -> Self {
        debug_assert!(side <= 64);
        Self { side, bits: vec![0; (side * side) as usize] }
    }

    fn set(&mut self, [x, y, z]: Cell) {
        self.bits[(z * self.side + y) as usize] |= 1 << x;
    }

    fn has(&self, [x, y, z]: Cell) -> bool {
        let inside = |v: i32| (v as u32) < self.side as u32;
        inside(x) && inside(y) && inside(z)
            && self.bits[(z * self.side + y) as usize] & (1 << x) != 0
    }
}

/// Emit each winning fine cube once, in brick-local coordinates. A leaf quarter
/// covers up to eight fine cubes. Keep those eight bits together instead of
/// inserting all of them (and the two-voxel halo) into the stems hash table.
fn paint_brick(
    wall: &Wall<'_>, b: Cell, solid: &impl Fn(Cell) -> bool,
    (stems, quarters, spurs): (Layer, Layer, Vec<Face>),
    mut emit: impl FnMut(Cell, Paint),
) {
    let cfg = wall.world;
    let supports = |q| quarters.contains_key(&super::canonical(q, 4, cfg)) || !wall.air(q, 4, solid);
    // Bunches see the unadorned surface, even across the seam. Evaluate just
    // the three sides touching the queried eighth where they need the halo.
    let surface = |p: Cell| {
        if stems.contains_key(&p) { return true; }
        let q = p.map(|v| v >> 1);
        quarters.contains_key(&q) && reach(cfg, b, q.map(|v| v >> 2)) <= BUNCH_LEAF_REACH
            && (0..3).any(|a| {
                let mut n = q;
                n[a] += 2 * (p[a] & 1) - 1;
                supports(n)
            })
    };
    let mut accents = Layer::default();
    for f in spurs {
        super::growth::bunch(wall, wall.faces[&f], &surface, solid, &mut accents);
    }

    const N: i32 = SIDE * 4;
    let local = |p: Cell, side: i32| -> Option<Cell> {
        let q: Cell = std::array::from_fn(|a| p[a] - b[a] * side);
        q.iter().all(|&v| (v as u32) < side as u32).then_some(q)
    };
    let index = |[x, y, z]: Cell| ((z * N + y) * N + x) as usize;
    let bit = |[x, y, z]: Cell| 1u8 << ((x & 1) | ((y & 1) << 1) | ((z & 1) << 2));
    let mut covered = vec![0u8; (N * N * N) as usize];
    // Accents cover foliage (priorities 4..6), which covers wood (1..3).
    for (p, paint) in accents {
        if let Some(q) = local(p, N * 2) {
            covered[index(q.map(|v| v >> 1))] |= bit(q);
            emit(q, paint);
        }
    }
    let mut occupied = Rows::new(N);
    for &p in quarters.keys() {
        if let Some(q) = local(p, N) {
            occupied.set(q);
        }
    }
    for (&p, &paint) in &quarters {
        let Some(q) = local(p, N) else { continue };
        let used = &mut covered[index(q)];
        let mut mask = *used;
        // Each supported side adds four eighths. Inside a world voxel there
        // can be neither a rock nor a seam. Only crossing it needs a world read.
        for (a, low) in [0x55u8, 0x33, 0x0f].into_iter().enumerate() {
            for (d, side) in [(-1, low), (1, !low)] {
                if mask & side == side { continue; }
                let mut n = q;
                n[a] += d;
                if occupied.has(n) || (n[a] >> 2 != q[a] >> 2 && {
                    let mut neighbour = p;
                    neighbour[a] += d;
                    supports(neighbour)
                }) {
                    mask |= side;
                }
            }
            if mask == 0xff { break; }
        }
        let mut leaves = mask & !*used;
        *used = mask;
        while leaves != 0 {
            let k = leaves.trailing_zeros() as i32;
            leaves &= leaves - 1;
            emit(std::array::from_fn(|a| 2 * q[a] + ((k >> a) & 1)), paint);
        }
    }
    for (p, paint) in stems {
        if let Some(q) = local(p, N * 2)
            && covered[index(q.map(|v| v >> 1))] & bit(q) == 0 {
            emit(q, paint);
        }
    }
}

/// One coarse cube. Bits 0..7 are a quarter cube's eighths, with eight
/// consecutive quarters in a half cube. Palette votes use the same two-stage
/// weighted majority (and low-colour tie break) as Grid::downsample.
#[derive(Default)]
struct Samples {
    tone: [u64; super::TONES],
    ball: bool,
}
impl Samples {
    fn add(&mut self, p: Cell, level: usize, tone: usize) {
        let octant = |shift| (p[0] >> shift & 1i32) | ((p[1] >> shift & 1i32) << 1) | ((p[2] >> shift & 1i32) << 2);
        let bit: i32 = octant(0) + 8 * octant(1);
        self.tone[tone] |= 1 << bit;
        // For quarter cubes every eighth centre passes the inscribed sphere.
        // In a half cube it passes iff at most one coordinate is in the outer pair.
        self.ball |= level < 2 || p.iter().filter(|&&v| matches!(v & 3, 0 | 3)).count() <= 1;
    }
    /// Whether the cell is drawn at `level` in `colour` (FRUIT-BUNCH, [`super::levels`]): by
    /// the ball, and in a bell's or bead's colour only when at least half its finest cells are
    /// set.
    fn drawn(&self, level: usize, colour: u32) -> bool {
        let set = self.tone.iter().fold(0u64, |a, &b| a | b).count_ones();
        self.ball && (!super::accent_colour(colour as u16) || set as f32 >= super::ACCENT_FILL[level] * (1u32 << (3 * level)) as f32)
    }
    fn colour(&self, level: usize) -> u32 {
        let winner = |votes: &[u32; super::TONES]| (0..super::TONES).rev().max_by_key(|&i| votes[i]).unwrap();
        if level < 2 {
            return winner(&self.tone.map(u64::count_ones)) as u32;
        }
        let mut votes = [0; super::TONES];
        for child in 0..8 {
            let weights = self.tone.map(|bits| ((bits >> (child * 8)) as u8).count_ones());
            votes[winner(&weights)] += weights.iter().sum::<u32>();
        }
        winner(&votes) as u32
    }
}

struct Stamp {
    world: Arc<()>,
    revision: u64,
    face: Face,
    spot: super::UV,
    // The face is common to every sample, so store it once.
    layers: [Vec<(Cell, super::Tone, u8)>; 2],
}

/// Direct-mapped, bounded sharing of face growth across intersecting halos and
/// LODs. The locks belong to the bakers. A miss never holds a lock during growth.
pub(super) struct StampCache(Vec<std::sync::Mutex<Option<Arc<Stamp>>>>);
impl Default for StampCache {
    fn default() -> Self {
        Self((0..4096).map(|_| Default::default()).collect())
    }
}
impl StampCache {
    fn apply(&self, world: &Arc<()>, revision: u64, face: Face, layers: [&mut super::Layer; 2],
             scratch: &mut [super::Layer; 2], make: impl FnOnce(&mut super::Layer, &mut super::Layer) -> super::UV) -> super::UV {
        use std::hash::BuildHasher;
        let hash = rustc_hash::FxBuildHasher.hash_one(face);
        let slot = &self.0[hash as usize % self.0.len()];
        let hit = slot.lock().unwrap().as_ref().filter(|s|
            s.revision == revision && s.face == face && Arc::ptr_eq(&s.world, world)).cloned();
        let stamp = hit.unwrap_or_else(|| {
            let [a, b] = scratch;
            let spot = make(a, b);
            let stamp = Arc::new(Stamp { world: world.clone(), revision, face, spot,
                layers: [a,b].map(|layer| layer.drain().map(|(p,c)| (p,c.tone,c.priority)).collect()) });
            *slot.lock().unwrap() = Some(stamp.clone());
            stamp
        });
        for (dst, src) in layers.into_iter().zip(&stamp.layers) {
            dst.reserve(src.len());
            for &(p, tone, priority) in src {
                super::ink(dst, p, super::Paint { face, tone, priority });
            }
        }
        stamp.spot
    }
}

/// Consecutive packed quads belonging to the same source face.
pub(super) struct OwnerRun {
    pub end: u32,
    pub face: Face,
    pub owner: u64,
}

impl Source {
    pub(super) fn survives(&self, run: &OwnerRun) -> bool {
        let record = |face: Face| self.faces.get(&brick(rock(face))).and_then(|bucket| bucket.get(&face));
        if !record(run.face).is_some_and(|(_, i)| i.draw.owner == run.owner) { return false; }
        let Some((x, y, z)) = crate::voxel::vine::front_cell(run.face, &self.config) else { return false; };
        cubarium_voxel_flora::FaceDir::ALL.into_iter().filter_map(|dir| {
            let (dx, dy, dz) = dir.offset();
            let [x,y,z] = super::canonical([x as i32-dx as i32, y as i32-dy as i32, z as i32-dz as i32], 1, &self.config);
            let face = Face::new(x as u32, y.try_into().ok()?, z.try_into().ok()?, dir);
            let (slot, i) = record(face)?;
            Some((crate::voxel::vine::CellKind::of(dir), *slot, i.draw.owner))
        }).min().is_some_and(|(_, _, owner)| owner == run.owner)
    }

    pub(super) fn set_brick(&mut self, b: Cell, revision: Option<u64>) {
        let cluster = b.map(|v| v / CLUSTER_BRICKS);
        if let Some(revision) = revision {
            *self.bricks.entry(b).or_insert_with(|| {
                let group = Arc::make_mut(&mut self.clusters).entry(cluster).or_default();
                Arc::make_mut(&mut group.0).insert(b);
                revision
            }) = revision;
        } else if self.bricks.remove(&b).is_some() {
            let clusters = Arc::make_mut(&mut self.clusters);
            let group = Arc::make_mut(&mut clusters.get_mut(&cluster).unwrap().0);
            group.remove(&b);
            if group.is_empty() {
                clusters.remove(&cluster);
            }
        }
    }

    /// Packed exposed quads of one physical brick at one level. A quad keeps its pick
    /// cell even when a strand or the billow spills outside the face's own front cell.
    pub fn bake(&self, b: Cell, level: usize) -> Vec<[u32; 2]> {
        self.bake_with_owners(b, level, None).0
    }

    pub(super) fn bake_with_owners(&self, b: Cell, level: usize, cache: Option<&StampCache>) -> (Vec<[u32; 2]>, Vec<OwnerRun>) {
        let cfg = &self.config;
        let lo = b.map(|v| v * SIDE);
        let mut rows = Vec::new();
        region(
            cfg,
            lo.map(|v| v - HALO),
            lo.map(|v| v + SIDE - 1 + HALO),
            |n| {
                if let Some(bucket) = self.faces.get(&n) {
                    rows.extend(
                        bucket
                            .values()
                            .filter(|(_, r)| reach(cfg, b, rock(r.draw.face)) <= HALO)
                            .copied(),
                    );
                }
            },
        );
        if !rows.iter().any(|(_, r)| might_paint(cfg, b, r.draw.face, 0)) {
            return (Vec::new(), Vec::new());
        }
        let mut winners = FxHashMap::default();
        winners.reserve(rows.len());
        let front = |f| {
            crate::voxel::vine::front_cell(f, cfg).map(|(x, y, z)| [x as i32, y as i32, z as i32])
        };
        for &(i, r) in &rows {
            if let Some(p) = front(r.draw.face) {
                let priority = (
                    crate::voxel::vine::CellKind::of(r.draw.face.dir),
                    i,
                    r.draw.owner,
                );
                let best = winners.entry(p).or_insert(priority);
                *best = (*best).min(priority);
            }
        }
        let wall = Wall::new(
            cfg,
            rows.into_iter()
                .map(|(_, r)| r)
                .filter(|r| front(r.draw.face).is_some_and(|p| winners[&p].2 == r.draw.owner)),
        );
        let solid = |[x, y, z]: Cell| {
            let i = cfg.index(x as i64, y as u32, z as u32);
            self.solid[i / 64] & (1 << (i % 64)) != 0
        };
        let look = &self.look;
        // Reuse the two face maps across misses in this brick. Draining them
        // into each stamp keeps only their storage, never another face's paint.
        let mut scratch = Default::default();
        let layers = wall.stamps(|f| might_paint(cfg, b, f, 2),
            |input, stems, quarters| {
                let f = input.draw.face;
                let p = rock(f);
                let grow = |a: &mut super::Layer, b: &mut super::Layer| wall.grow(input, look, &solid, a, b);
                // At most three more cells are needed for a neighbour, its front
                // arbitration, and stair links. Never share a truncated halo seed.
                if let Some(cache) = cache && reach(cfg, b, p) <= HALO - 3
                    && let Some(&revision) = self.bricks.get(&brick(p)) {
                    cache.apply(&self.world_id, revision, f, [stems, quarters], &mut scratch, grow)
                } else {
                    grow(stems, quarters)
                }
            });
        let mut order = Vec::new();
        let mut blocks = FxHashMap::default();
        paint_brick(&wall, b, &solid, layers, |local, paint| {
            // Finest cells are already unique. Only coarser levels need a vote.
            if level == 0 {
                order.push((local, paint.face, paint.tone as u32));
                return;
            }
            let q = local.map(|v| v >> level);
            // The ordered specimen layer gives the first finest coordinate the pick.
            let owner = (local, paint.face);
            let (samples, current) = blocks.entry(q).or_insert_with(|| (Samples::default(), owner));
            samples.add(local, level, paint.tone as usize);
            *current = (*current).min(owner);
        });
        for (q, (samples, (_, face))) in blocks {
            let colour = samples.colour(level);
            if samples.drawn(level, colour) {
                order.push((q, face, colour));
            }
        }
        let mut drawn = Rows::new(SIDE * 8 >> level);
        for &(q, _, _) in &order {
            drawn.set(q);
        }
        order.sort_unstable_by_key(|&([x,y,z], _, _)| x | (y << 6) | (z << 12));
        // VINE-PREP: the quads grouped by side (`k`), each side's in the cubes' order, so a
        // copy draws only the sides that can face the eye (`render_core::vine::side_runs`);
        // each side keeps its own owner runs.
        let mut sides: [(Vec<[u32; 2]>, Vec<OwnerRun>); 6] = Default::default();
        for (q, face, colour) in order {
            let Some(pick) = front(face) else { continue };
            let p = q.map(|v| v << level);
            let air: Cell = std::array::from_fn(|a| lo[a] + p[a] / 8);
            let delta = |a: usize, period: i32| {
                let mut d = pick[a] - air[a];
                if period > 0 {
                    d = (d + period / 2).rem_euclid(period) - period / 2;
                }
                debug_assert!((-4..4).contains(&d));
                (d as u32) & 7
            };
            let owner = delta(0, cfg.width as i32)
                | delta(1, 0) << 3
                | delta(
                    2,
                    if cfg.topology.wraps_z() {
                        cfg.depth as i32
                    } else {
                        0
                    },
                ) << 6;
            for (k, (axis, sign)) in [(2, -1), (1, 1), (2, 1), (0, -1), (0, 1), (1, -1)]
                .into_iter()
                .enumerate()
            {
                let mut other = q;
                other[axis] += sign;
                if drawn.has(other) {
                    continue;
                }
                let xyz = p[0] as u32 | (p[1] as u32) << 6 | (p[2] as u32) << 12;
                let (faces, runs) = &mut sides[k];
                // VINE-VARY: the tone takes four bits (23..27; `Tone`'s fourteen).
                faces.push([
                    xyz | (k as u32) << 18
                        | (level as u32) << 21
                        | colour << 23,
                    owner,
                ]);
                let end = faces.len() as u32;
                if let Some(last) = runs.last_mut().filter(|last| last.face == face) {
                    last.end = end;
                } else {
                    runs.push(OwnerRun { end, face, owner: wall.faces[&face].draw.owner });
                }
            }
        }
        let mut faces = Vec::with_capacity(sides.iter().map(|s| s.0.len()).sum());
        let mut runs: Vec<OwnerRun> = Vec::with_capacity(sides.iter().map(|s| s.1.len()).sum());
        for (side, side_runs) in sides {
            let base = faces.len() as u32;
            faces.extend(side);
            for run in side_runs {
                let end = base + run.end;
                match runs.last_mut() {
                    Some(last) if last.face == run.face => last.end = end,
                    _ => runs.push(OwnerRun { end, ..run }),
                }
            }
        }
        (faces, runs)
    }
}

#[cfg(test)]
pub(super) fn empty_source(config: Config) -> Source {
    Source {
        config,
        look: Default::default(),
        world_id: Arc::new(()),
        bricks: Default::default(),
        clusters: Default::default(),
        membership: Default::default(),
        faces: Default::default(),
        solid: Default::default(),
        revision: 0,
        changes: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel_flora::{FaceDir, FaceDraw, SpurPhase};

    #[test]
    fn cropping_leaves_keeps_the_outer_brick_until_the_owner_changes() {
        use cubarium_voxel::{CellEdit, Material, World};
        use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};
        let mut world = World::empty(Config { width: 32, height: 24, depth: 32, ..Default::default() });
        let mut flora = Flora::new(FloraConfig::default());
        let root = |x| Site { x, y: 9, z: 9 };
        let seed = |x| VineSeed {
            root: root(x), first: Face::new(x, 10, 10, FaceDir::NegZ), reserve: 1., lineage: None,
        };
        for x in [19, 10] {
            world.apply_batch(&[
                CellEdit { x: x.into(), y: 9, z: 9, material: Material::Soil },
                CellEdit { x: x.into(), y: 10, z: 10, material: Material::Rock },
            ]);
            flora.seed_vine(&world, seed(x)).unwrap();
        }
        let mut publisher = Publisher::default();
        publisher.update(&world.view(), flora.view(), false, true, &[]);
        let old = publisher.source.clone().unwrap();
        // The second brick starts at x=16, six cells from the bite.
        let (near, outer) = ([1, 1, 1], [2, 1, 1]);
        assert!(!old.bake(outer, 0).is_empty());
        flora.crop(seed(10).first, flora.config().latticevine.leaf_mass).unwrap();
        publisher.update(&world.view(), flora.view(), false, false, &[]);
        let cropped = publisher.source.clone().unwrap();
        assert_ne!(cropped.bricks[&near], old.bricks[&near]);
        assert_eq!(cropped.bricks[&outer], old.bricks[&outer]);
        assert!(!cropped.changes.back().unwrap().1.contains(&outer));
        for level in 0..3 {
            assert_eq!(cropped.bake(outer, level), old.bake(outer, level));
        }
        // Replacing the owner in the same slot must still update the full halo.
        assert_eq!(flora.clear_vines_at(root(10)), 1);
        flora.seed_vine(&world, seed(10)).unwrap();
        publisher.update(&world.view(), flora.view(), false, false, &[]);
        let replaced = publisher.source.unwrap();
        assert_ne!(replaced.bricks[&outer], cropped.bricks[&outer]);
        assert_eq!(replaced.membership[&outer], replaced.revision);
        assert!(replaced.changes.back().unwrap().1.contains(&outer));
    }

    #[test]
    fn sparse_publication_keeps_distant_pages_and_the_readers_picture() {
        use cubarium_voxel::{CellEdit, Material, World};
        use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};
        let c = Config { width: 96, height: 16, depth: 32, ..Config::default() };
        let mut world = World::empty(c.clone());
        let mut flora = Flora::new(FloraConfig::default());
        let root = |x| Site { x, y: 3, z: 4 };
        // The nearest face is last so removing it cannot swap a distant record.
        for x in [40, 72, 8] {
            world.apply_batch(&[
                CellEdit { x: x.into(), y: 3, z: 4, material: Material::Soil },
                CellEdit { x: x.into(), y: 4, z: 5, material: Material::Rock },
            ]);
            flora.seed_vine(&world, VineSeed {
                root: root(x), first: Face::new(x, 4, 5, FaceDir::NegZ),
                reserve: 1., lineage: None,
            }).unwrap();
        }
        let mut publisher = Publisher::default();
        publisher.update(&world.view(), flora.view(), false, true, &[]);
        let old = publisher.source.clone().unwrap();
        let near = [1, 0, 0];
        let quads = old.bake(near, 0);
        assert!(!quads.is_empty());
        world.apply_batch(&[CellEdit { x: 9, y: 4, z: 4, material: Material::Rock }]);
        publisher.update(&world.view(), flora.view(), true, false, &[9 + c.width * (4 + c.height * 4)]);
        let rock = publisher.source.clone().unwrap();
        assert_ne!(rock.bricks[&near], old.bricks[&near]);
        assert!(Arc::ptr_eq(&rock.clusters, &old.clusters));
        assert!(Arc::ptr_eq(&rock.membership.0, &old.membership.0));
        assert!(Arc::ptr_eq(&rock.faces.0, &old.faces.0));
        assert!(!Arc::ptr_eq(&rock.solid.0[0], &old.solid.0[0]));
        assert!(Arc::ptr_eq(&rock.solid.0[1], &old.solid.0[1]));
        assert_eq!(flora.clear_vines_at(root(8)), 1);
        publisher.update(&world.view(), flora.view(), false, false, &[]);
        let new = publisher.source.unwrap();
        assert!(!new.bricks.contains_key(&near));
        for x in [5, 9] {
            let k = page([x, 0, 0]);
            assert!(Arc::ptr_eq(&new.bricks.0[&k], &old.bricks.0[&k]));
            assert!(Arc::ptr_eq(&new.faces.0[&k], &old.faces.0[&k]));
        }
        assert!(Arc::ptr_eq(&new.clusters[&[1, 0, 0]].0, &old.clusters[&[1, 0, 0]].0));
        assert_eq!(old.bake(near, 0), quads);
    }

    #[test]
    fn brick_masks_match_whole_surfaces_at_partial_bricks_and_seams() {
        use cubarium_voxel::Topology;
        for topology in [Topology::Ring, Topology::Torus] {
            // The first brick's two-voxel halo includes the whole wall. The
            // opposite bricks are partial on all axes, with open or wrapped Z.
            let cfg = Config { width: 10, height: 10, depth: 10, topology, ..Default::default() };
            let mut inputs = Vec::new();
            for x in [0, 1, 6, 7, 8, 9] {
                for z in [0, 1, 7, 8, 9] {
                    let face = Face::new(x, 8, z, FaceDir::Down);
                    let spur = if x == 0 { SpurPhase::Fruit } else if z == 7 { SpurPhase::Flower } else { SpurPhase::Bare };
                    inputs.push(Input {
                        draw: FaceDraw { face, owner: 1 + u64::from(x), leafiness: 1.,
                            rooted: true, dormant: z == 1, spur },
                        parent: None, distance: 0, lip_root: false,
                    });
                }
            }
            let wall = Wall::new(&cfg, inputs);
            let reads = std::cell::Cell::new(0);
            let solid = |[x, y, z]: Cell| {
                reads.set(reads.get() + 1);
                y == 8 || (y == 7 && x == 2 && z == 9)
            };
            let look = Look::default();
            let layers = wall.stamps(|_| true, |r, s, q| wall.grow(r, &look, &solid, s, q));
            let (mut expected, quarters, spurs) = layers.clone();
            reads.set(0);
            wall.paint(&solid, &mut expected, quarters, spurs);
            let reference_reads = reads.get();
            let mut got = Layer::default();
            for k in 0..8 {
                let b: Cell = std::array::from_fn(|i| (k >> i) & 1);
                reads.set(0);
                paint_brick(&wall, b, &solid, layers.clone(), |local, paint| {
                    let p = std::array::from_fn(|i| b[i] * SIDE * 8 + local[i]);
                    assert!(got.insert(p, paint).is_none(), "duplicate fine cube {p:?}");
                });
                if k == 0 {
                    eprintln!("{topology:?} first brick: {} quarters, {} fine cubes, solid reads {reference_reads} -> {}",
                        layers.1.len(), got.len(), reads.get());
                }
            }
            assert_eq!(got.len(), expected.len());
            for (p, paint) in expected {
                assert_eq!(got.get(&p), Some(&paint), "{topology:?} at {p:?}");
            }
        }
    }

    #[test]
    fn bounded_brick_bakes_match_the_unclipped_specimen_at_all_levels() {
        let mut s = empty_source(Config { width: 24, height: 16, depth: 24,
            topology: cubarium_voxel::Topology::Torus, ..Default::default() });
        let mut bits = vec![0u64; (24 * 16 * 24) / 64];
        let mut inputs = Vec::new();
        for x in [0, 1, 6, 7, 8, 9, 22, 23] {
            for y in 6..10 {
                let z = if x < 8 { 7 } else { 8 };
                let dir = if y == 6 { FaceDir::Down } else { FaceDir::PosZ };
                let face = Face::new(x, y, z, dir);
                let input = Input {
                    draw: FaceDraw { face, owner: 7, leafiness: if x == 7 { 0.2 } else { 0.5 },
                        rooted: true, dormant: false, spur: if y % 2 == 0 { SpurPhase::Fruit } else { SpurPhase::Flower } },
                    parent: None, distance: 0, lip_root: false,
                };
                Arc::make_mut(s.faces.entry(brick(rock(face))).or_default()).insert(face, (inputs.len(), input));
                s.set_brick(brick(rock(face)), Some(1));
                inputs.push(input);
                let i = s.config.index(x.into(), y, z);
                bits[i / 64] |= 1 << (i % 64);
            }
        }
        s.solid = Solid::from_bits(&bits);
        check_bricks_against_wall(&s, inputs);
    }

    #[test]
    fn vines_competing_across_both_seams_keep_the_winning_faces_and_picks() {
        let mut s = empty_source(Config { width: 10, height: 8, depth: 10,
            topology: cubarium_voxel::Topology::Torus, ..Default::default() });
        let make = |face, owner, spur| Input {
            draw: FaceDraw { face, owner, leafiness: 1., rooted: true, dormant: false, spur },
            parent: None, distance: 0, lip_root: false,
        };
        // Both face (0, 4, 9). The flush face across Z beats the side face
        // across X, even though the side has the earlier slot. Its rock stays.
        let side = make(Face::new(9, 4, 9, FaceDir::PosX), 7, SpurPhase::Flower);
        let flush = make(Face::new(0, 4, 0, FaceDir::NegZ), 19, SpurPhase::Fruit);
        let neighbour = make(Face::new(1, 4, 0, FaceDir::NegZ), 23, SpurPhase::Flower);
        let mut bits = vec![0u64; (10usize * 8 * 10).div_ceil(64)];
        for (slot, input) in [side, flush, neighbour].into_iter().enumerate() {
            let f = input.draw.face;
            let i = s.config.index(f.x.into(), f.y, f.z);
            bits[i / 64] |= 1 << (i % 64);
            let b = brick(rock(f));
            Arc::make_mut(s.faces.entry(b).or_default()).insert(f, (slot, input));
            s.set_brick(b, Some(1));
        }
        s.solid = Solid::from_bits(&bits);
        check_bricks_against_wall(&s, [flush, neighbour]);
    }

    fn check_bricks_against_wall(s: &Source, winners: impl IntoIterator<Item = Input>) {
        use super::super::{Tone, levels};
        let wall = Wall::new(&s.config, winners);
        let cubes = wall.cubes(&s.look, |[x,y,z]| {
            let i = s.config.index(i64::from(x), y as u32, z as u32);
            s.solid[i / 64] & (1 << (i % 64)) != 0
        });
        assert!(!cubes.is_empty());
        let mut bricks: BTreeMap<Cell, Vec<(Cell, Tone)>> = BTreeMap::new();
        for (&p, &(_, tone)) in &cubes {
            let b = brick(p.map(|v| v / 8));
            bricks.entry(b).or_default().push((std::array::from_fn(|a| p[a] - b[a]*64), tone));
        }
        let cache = StampCache::default();
        for (b, cells) in bricks {
            for (level, g) in levels(cells).iter().enumerate() {
                let mut owners = BTreeMap::new();
                for (&p, &(face, _)) in &cubes {
                    owners.entry(p.map(|v| v >> level)).or_insert(face);
                }
                let mut expected = Vec::new();
                for (i, &on) in g.drawn.iter().enumerate() {
                    if !on { continue; }
                    let q = g.grid.voxel(i);
                    let p = q.map(|v| (v << level) as u32);
                    for (k,(a,d)) in [(2,-1),(1,1),(2,1),(0,-1),(0,1),(1,-1)].into_iter().enumerate() {
                        let mut n = q;
                        n[a] += d;
                        if !g.grid.index(n).is_some_and(|j| g.drawn[j]) {
                            expected.push(p[0] | p[1]<<6 | p[2]<<12 | (k as u32)<<18 |
                                (level as u32)<<21 | u32::from(g.grid.colour[i])<<23);
                        }
                    }
                }
                // VINE-PREP: grouped by side, each side's quads in the cubes' order.
                expected.sort_by_key(|w| (w >> 18) & 7);
                let actual: Vec<_> = s.bake(b, level).into_iter().map(|p| p[0]).collect();
                assert_eq!(actual, expected, "brick {b:?}, level {level}");
                let (cached, runs) = s.bake_with_owners(b, level, Some(&cache));
                assert_eq!(cached, s.bake(b, level), "shared seeds changed geometry or picks");
                let mut start = 0;
                for run in runs {
                    assert_eq!(run.owner, wall.faces[&run.face].draw.owner);
                    for &[packed, offset] in &cached[start..run.end as usize] {
                        let p: Cell = std::array::from_fn(|i| b[i] * 64 + ((packed >> (6*i)) & 63) as i32);
                        assert_eq!(run.face, owners[&p.map(|v| v >> level)]);
                        let pick = std::array::from_fn(|i| p[i] / 8 + (((offset >> (3*i)) & 7) as i32 ^ 4) - 4);
                        let (x, y, z) = crate::voxel::vine::front_cell(run.face, &s.config).unwrap();
                        assert_eq!(super::super::canonical(pick, 1, &s.config), [x as i32, y as i32, z as i32]);
                    }
                    start = run.end as usize;
                }
                assert_eq!(start, cached.len());
            }
        }
    }

    #[test]
    fn replacing_a_stamp_keeps_only_the_new_faces_paint() {
        use super::super::{Layer, Paint, Tone};
        let cache = StampCache(vec![Default::default()]); // Force every key into the same slot.
        let mut scratch = Default::default();
        let (old, new) = (Arc::new(()), Arc::new(()));
        let a = Face::new(1, 3, 2, FaceDir::PosZ);
        let b = Face::new(2, 3, 2, FaceDir::PosZ);
        for (world, revision, face, x) in [(&old, 1, a, 1), (&old, 1, b, 2),
                                           (&old, 2, b, 3), (&new, 2, b, 4)] {
            for hit in [false, true] {
                let mut layers: [Layer; 2] = Default::default();
                cache.apply(world, revision, face, layers.each_mut(), &mut scratch, |stems, quarters| {
                    assert!(!hit, "same stamp should be a cache hit");
                    stems.insert([x, 0, 0], Paint { priority: 1, face, tone: Tone::Runner });
                    quarters.insert([x, 1, 0], Paint { priority: 2, face, tone: Tone::Leaf });
                    [0, 0]
                });
                for (layer, y) in layers.iter().zip(0..) {
                    assert_eq!(layer.len(), 1);
                    assert_eq!(layer[&[x, y, 0]].face, face);
                }
            }
        }
    }

    #[test]
    fn two_owners_facing_one_air_cell_draw_only_the_plain_winner() {
        let make = |face, owner| Input {
            draw: FaceDraw {
                face,
                owner,
                leafiness: 0.5,
                rooted: true,
                dormant: false,
                spur: SpurPhase::Bare,
            },
            parent: None,
            distance: 0,
            lip_root: false,
        };
        let flush = make(Face::new(8, 6, 5, FaceDir::NegZ), 19);
        let side = make(Face::new(7, 6, 4, FaceDir::PosX), 7);
        let mut s = empty_source(Config {
            width: 32,
            height: 16,
            depth: 32,
            ..Default::default()
        });
        let mut bits = vec![0u64; (32 * 16 * 32) / 64];
        for r in [side, flush] {
            let f = r.draw.face;
            let i = s.config.index(f.x.into(), f.y, f.z);
            bits[i / 64] |= 1 << (i % 64);
        }
        s.solid = Solid::from_bits(&bits);
        let put = |s: &mut Source, order, r: Input| {
            let f = r.draw.face;
            Arc::make_mut(s.faces.entry(brick(rock(f))).or_default()).insert(f, (order, r));
        };
        put(&mut s, 1, flush);
        let b = [1, 0, 0];
        let expected = s.bake(b, 0);
        assert!(!expected.is_empty());
        put(&mut s, 0, side);
        assert_eq!(s.bake(b, 0), expected);
        let (_, runs) = s.bake_with_owners(b, 0, None);
        assert!(runs.iter().all(|r| s.survives(r)));
        // Remove one vine while another still owns the shared pick cell. A stale
        // brick must clip the removed contributor even though the cell is marked.
        Arc::make_mut(s.faces.get_mut(&brick(rock(flush.draw.face))).unwrap()).remove(&flush.draw.face);
        assert!(runs.iter().all(|r| !s.survives(r)));
        let mixed = [
            OwnerRun { face: side.draw.face, owner: side.draw.owner, end: 3 },
            OwnerRun { face: flush.draw.face, owner: flush.draw.owner, end: 7 },
            OwnerRun { face: side.draw.face, owner: side.draw.owner, end: 11 },
        ];
        assert_eq!(super::super::draw::surviving_ranges(&s, &mixed).unwrap().as_ref(), &[0..3, 7..11]);
    }

    #[test]
    fn spill_into_another_mark_keeps_the_painting_faces_pick() {
        // An underside above a bare side runner. Both have their own plain
        // mark. A strand hanging below the underside can enter the side mark.
        let make = |face, owner, dormant| Input {
            draw: FaceDraw { face, owner, dormant, rooted: true, leafiness: 1.,
                spur: SpurPhase::Bare },
            parent: None, distance: 0, lip_root: false,
        };
        let canopy = make(Face::new(7, 8, 7, FaceDir::Down), 7, false);
        let runner = make(Face::new(8, 6, 7, FaceDir::NegX), 9, true);
        let mut source = empty_source(Config { width: 16, height: 16, depth: 16,
            ..Default::default() });
        let mut bits = vec![0; 16 * 16 * 16 / 64];
        for (slot, input) in [canopy, runner].into_iter().enumerate() {
            let f = input.draw.face;
            let i = source.config.index(f.x.into(), f.y, f.z);
            bits[i / 64] |= 1 << (i % 64);
            Arc::make_mut(source.faces.entry(brick(rock(f))).or_default()).insert(f, (slot, input));
        }
        source.solid = Solid::from_bits(&bits);
        let cubes = Wall::new(&source.config, [canopy, runner]).cubes(&Look::default(),
            |p| [rock(canopy.draw.face), rock(runner.draw.face)].contains(&p));
        let mut crossed = 0;
        for [packed, offset] in source.bake([0; 3], 0) {
            let p = [0, 6, 12].map(|shift| ((packed >> shift) & 63u32) as i32);
            let air = p.map(|n| n / 8);
            if air != [7, 6, 7] || cubes[&p].0 != canopy.draw.face { continue; }
            crossed += 1;
            let signed = [0, 3, 6].map(|s| (((offset >> s) & 7u32) as i32 ^ 4) - 4);
            let pick: Cell = std::array::from_fn(|i| air[i] + signed[i]);
            assert_eq!(pick, [7, 7, 7], "underside cube {p:?} in the side runner's mark");
        }
        assert!(crossed > 0, "the underside must expose a strand inside the other mark");
    }
}
