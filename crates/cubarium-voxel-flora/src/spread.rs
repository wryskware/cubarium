//! **The plant step spread over its clock** (PLANT-SPREAD, 2026-11-02).
//!
//! The plant layer steps once every [`FloraConfig::step_every`] world ticks. Stepped whole,
//! that one tick carried every stand's work (0.2–0.3 s on a grown 512² world) and the app
//! froze on it. Spread, the world's columns are split into [`FloraConfig::plant_slices`]
//! **slices** and each tick of the clock steps one slice: its stands, ground, the vines rooted
//! in it (with every face they own, PLANT-SPREAD F) and field cells. Stands and vines
//! measure their own elapsed time. On a stable schedule each site steps once per `step_every`
//! ticks; only the tick it steps on moves. Births, deaths and every derived cache follow on
//! the slice's own tick, so no part of the world waits for a cycle's end.
//!
//! Which slice a site belongs to is one function, [`SliceMap::slice_of`]: contiguous bands
//! of `x` (the default) or square tiles of columns dealt to slices in a seeded shuffle
//! ([`FloraConfig::plant_slice_tile`]). Every phase reads it through [`Active`], so another
//! assignment changes this file only.
//!
//! What a slice's step reads of the rest of the world (shade from a neighbour's crown, a
//! shared root cell's water, a seed landing over the edge) is that neighbour as its own last
//! step left it: an order effect at a slice's edge, accepted (Wrysk, 2026-11-02).
//!
//! `plant_slices = 1` is the whole step, exactly as before.

use std::sync::Arc;

use crate::splice::Splices;
use crate::{FloraConfig, Ground, Site};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum PlaySpeed {
    One,
    Two,
    Three,
}

/// The schedule actually being visited. A live change can request another one
/// while this one finishes its first traversal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Schedule {
    pub every: u32,
    pub slices: u32,
    pub tile: u32,
}

impl Schedule {
    pub(crate) fn of(config: &FloraConfig, speed: PlaySpeed) -> Self {
        let every = match speed {
            PlaySpeed::One => config.step_every,
            PlaySpeed::Two => config.step_every_2x,
            PlaySpeed::Three => config.step_every_3x,
        }.max(1);
        Self { every, slices: slices_at(config.plant_slices, config.step_every, every), tile: config.plant_slice_tile }
    }
}

/// **The slices at a speed's period** (CLOCK-3X, 2026-12-03): `plant_slices` is the count at
/// the 1x period `step_every`, and a speed with period `every` takes that count scaled by
/// `every / step_every`, rounded to nearest, so each tick carries the same share of the
/// plants at every speed (40 slices over 40 ticks at 1x, 120 over 120 at 3x: one slice every
/// tick at both). The 1x count is first held to `1..=step_every`, the result to
/// `1..=every`. `1` stays the whole step at every speed: it is a mode, not a share.
/// With equal periods this is the 1x count unchanged.
fn slices_at(base: u32, base_every: u32, every: u32) -> u32 {
    let cap = every.min(u16::MAX.into());
    let base_every = base_every.max(1);
    let base = base.clamp(1, base_every);
    if base == 1 {
        return 1;
    }
    let scaled = (u64::from(base) * u64::from(every) + u64::from(base_every) / 2) / u64::from(base_every);
    (scaled.min(u64::from(u32::MAX)) as u32).clamp(1, cap)
}

/// The world's columns split into slices ([`SliceMap::slice_of`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SliceMap {
    slices: u32,
    width: u32,
    depth: u32,
    wrap_z: bool,
    /// Tiles' side in columns; 0 for bands of `x`.
    tile: u32,
    tiles_x: u32,
    /// Ordered tile runs for each slice, prepared once with the map.
    runs: Arc<[Vec<TileRun>]>,
    /// Per tile `tz * tiles_x + tx`, its slice.
    table: Arc<[u16]>,
    /// Per column `x * depth + z`, its slice: one load per [`Active::has`]. x-major, as the
    /// stand and ground lists are, so a pass over either reads it in order (PLANT-SPREAD D).
    cols: Arc<[u16]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TileRun {
    x: u32,
    pub z0: u32,
    pub z1: u32,
}

/// A fixed key for the tiles' shuffle: a numeric, not ecology.
const TILE_SHUFFLE_KEY: u64 = 0x5052_4541_445f_5449;

impl SliceMap {
    pub(crate) fn new(slices: u32, tile: u32, wrap: cubarium_voxel::Wrap) -> SliceMap {
        let slices = slices.clamp(1, u32::from(u16::MAX));
        let (width, depth) = (wrap.width.max(1), wrap.depth.max(1));
        let (tiles_x, tiles_z, table): (u32, u32, Arc<[u16]>) = if tile == 0 {
            (0, 0, Arc::from(Vec::new()))
        } else {
            let (tx, tz) = (width.div_ceil(tile), depth.div_ceil(tile));
            // Dealt round-robin in a keyed shuffle: every slice gets as many tiles as any
            // other, give or take one, and neighbours fall on unrelated ticks.
            let mut order: Vec<u32> = (0..tx * tz).collect();
            order.sort_by_key(|&t| cubarium_voxel::mix(TILE_SHUFFLE_KEY ^ u64::from(t)));
            let mut table = vec![0u16; (tx * tz) as usize];
            for (i, &t) in order.iter().enumerate() {
                table[t as usize] = (i as u32 % slices) as u16;
            }
            (tx, tz, Arc::from(table))
        };
        let mut runs = vec![Vec::<TileRun>::new(); slices as usize];
        for tx in 0..tiles_x {
            for tz in 0..tiles_z {
                let slice = table[(tz * tiles_x + tx) as usize] as usize;
                let (x, z0) = (tx * tile, tz * tile);
                let z1 = z0.saturating_add(tile).min(depth);
                match runs[slice].last_mut() {
                    Some(last) if last.x == x && last.z1 == z0 => last.z1 = z1,
                    _ => runs[slice].push(TileRun { x, z0, z1 }),
                }
            }
        }
        let mut map = SliceMap { slices, width, depth, wrap_z: wrap.wrap_z, tile, tiles_x, runs: runs.into(), table, cols: Arc::from(Vec::new()) };
        let cols: Vec<u16> = (0..width).flat_map(|x| (0..depth).map(move |z| (x, z))).map(|(x, z)| map.slice_by_rule(x, z) as u16).collect();
        map.cols = Arc::from(cols);
        map
    }

    /// How many slices it cuts the world into.
    pub(crate) fn count(&self) -> u32 {
        self.slices
    }

    /// Whether `other` is this very map (the one table both were cloned from): what a list
    /// filed by a map's slices checks before it trusts its filing.
    pub(crate) fn same(&self, other: &SliceMap) -> bool {
        Arc::ptr_eq(&self.cols, &other.cols)
    }

    /// Whether this map is the one for `slices`, `tile` and `wrap`.
    pub(crate) fn fits(&self, slices: u32, tile: u32, wrap: cubarium_voxel::Wrap) -> bool {
        self.slices == slices.clamp(1, u32::from(u16::MAX))
            && self.tile == tile
            && self.width == wrap.width.max(1)
            && self.depth == wrap.depth.max(1)
            && self.wrap_z == wrap.wrap_z
    }

    /// **Which slice column `(x, z)` steps with** ([`SliceMap::slice_by_rule`], tabled).
    #[inline]
    pub(crate) fn slice_of(&self, x: u32, z: u32) -> u32 {
        let (x, z) = (x.min(self.width - 1), z.min(self.depth - 1));
        u32::from(self.cols[(x * self.depth + z) as usize])
    }

    /// The rule itself. Bands: `x · slices / width`; tiles: the tile's dealt slice.
    fn slice_by_rule(&self, x: u32, z: u32) -> u32 {
        if self.tile == 0 {
            (u64::from(x.min(self.width - 1)) * u64::from(self.slices) / u64::from(self.width)) as u32
        } else {
            let tx = x.min(self.width - 1) / self.tile;
            let tz = z.min(self.depth - 1) / self.tile;
            u32::from(self.table[(tz * self.tiles_x + tx) as usize])
        }
    }

    /// The x ranges and ordered z runs used to find this slice's stands.
    pub(crate) fn z_runs(&self, k: u32) -> impl Iterator<Item = (std::ops::Range<u32>, &[TileRun])> {
        self.runs[k as usize].chunk_by(|a, b| a.x == b.x).map(|rows| {
            let x = rows[0].x;
            (x..x.saturating_add(self.tile).min(self.width), rows)
        })
    }

    /// Band `k`'s columns of `x`, `[lo, hi)` (bands only).
    fn band(&self, k: u32) -> (u32, u32) {
        let edge = |k: u32| (u64::from(k) * u64::from(self.width)).div_ceil(u64::from(self.slices)) as u32;
        (edge(k), edge(k + 1))
    }
}

/// **The sites a tick's plant step covers**: every site (the whole step), or one slice's.
#[derive(Clone, Debug)]
pub(crate) struct Active {
    map: Option<SliceMap>,
    k: u32,
}

impl Active {
    /// The whole layer.
    pub(crate) fn all() -> Active {
        Active { map: None, k: 0 }
    }

    pub(crate) fn slice(map: SliceMap, k: u32) -> Active {
        if map.slices <= 1 { Active::all() } else { Active { map: Some(map), k } }
    }

    /// Whether this step covers everything.
    pub(crate) fn is_all(&self) -> bool {
        self.map.is_none()
    }

    /// The slice map of a spread step (`None` for the whole layer).
    pub(crate) fn map(&self) -> Option<&SliceMap> {
        self.map.as_ref()
    }

    /// The slice stepped (0 for the whole layer).
    pub(crate) fn index(&self) -> u32 {
        self.k
    }

    /// Whether column `(x, z)` steps now.
    #[inline]
    pub(crate) fn col(&self, x: u32, z: u32) -> bool {
        self.map.as_ref().is_none_or(|m| m.slice_of(x, z) == self.k)
    }

    /// Whether `site` steps now.
    #[inline]
    pub(crate) fn has(&self, site: Site) -> bool {
        self.col(site.x, site.z)
    }

    /// Whether some column within `reach` columns of `site` (a square, wrapped as the world
    /// wraps) steps now: what may read `site`'s state this step.
    pub(crate) fn near(&self, site: Site, reach: i64) -> bool {
        let Some(m) = &self.map else { return true };
        let reach = reach.max(0);
        let (w, d) = (i64::from(m.width), i64::from(m.depth));
        if m.tile == 0 {
            if 2 * reach + 1 >= w {
                return true;
            }
            let (lo, hi) = m.band(self.k);
            let (lo, hi) = (i64::from(lo), i64::from(hi));
            let x = i64::from(site.x);
            // The interval [x - reach, x + reach] against the band, on the ring of x.
            [-w, 0, w].iter().any(|&shift| x - reach <= hi - 1 + shift && x + reach >= lo + shift)
        } else {
            let t = i64::from(m.tile);
            let (x, z) = (i64::from(site.x), i64::from(site.z));
            let xs_all = 2 * reach + 1 >= w;
            let zs_all = 2 * reach + 1 >= d && m.wrap_z;
            // Every tile the square touches, a column per tile step (repeats are harmless).
            let mut pz = if zs_all { 0 } else { z - reach };
            let z_end = if zs_all { d - 1 } else { z + reach };
            while pz <= z_end {
                let qz = if m.wrap_z { pz.rem_euclid(d) } else { pz.clamp(0, d - 1) };
                let tz = (qz / t) as u32;
                let mut px = if xs_all { 0 } else { x - reach };
                let x_end = if xs_all { w - 1 } else { x + reach };
                while px <= x_end {
                    let qx = px.rem_euclid(w);
                    let tx = (qx / t) as u32;
                    if u32::from(m.table[(tz * m.tiles_x + tx) as usize]) == self.k {
                        return true;
                    }
                    // To the tile's end, or the world's (its last tile may be narrower).
                    px += (t - qx % t).min(w - qx).max(1);
                }
                pz += if m.wrap_z || (0..d).contains(&pz) { (t - qz % t).min(d - qz).max(1) } else { 1 };
            }
            false
        }
    }

    /// The stands this step covers, ascending indices into `stands` (sorted by site).
    pub(crate) fn stands(&self, stands: &crate::StandStore) -> Vec<u32> {
        self.count_stand_scan(stands.len());
        self.sorted(stands.len(), |i| stands[i].site)
    }

    /// Whether finding this step's entries in a list reads every entry (a map of tiles).
    fn scans(&self) -> bool {
        self.map.as_ref().is_some_and(|m| m.tile != 0)
    }

    /// [`SpreadWork`]: a pass over `n` entries of the stand list, if it scans.
    fn count_stand_scan(&self, n: usize) {
        if self.scans() {
            work(|w| w.membership_scanned += n as u64);
        }
    }

    #[cfg(test)]
    pub(crate) fn ground(&self, ground: &[Ground]) -> Vec<u32> {
        GroundSlices::default().members(self, ground)
    }

    /// Terrain pruning originally swept the clamped sites after finding any
    /// unsupported member. In band mode the sorted range ends at the world
    /// edge; a deposit beyond it can still be in that sweep.
    #[cfg(test)]
    pub(crate) fn unsupported(&self, mine: &[u32], n: usize, site: impl Fn(usize) -> Site + Sync, supported: impl Fn(Site) -> bool + Sync) -> Vec<usize> {
        self.unsupported_with(mine, n, site, supported, 1)
    }

    /// [`Active::unsupported`] with `mine` read in contiguous runs over `threads` of the
    /// compute pool and joined in order (PAR-START): the same list at any thread count.
    pub(crate) fn unsupported_with(&self, mine: &[u32], n: usize, site: impl Fn(usize) -> Site + Sync, supported: impl Fn(Site) -> bool + Sync, threads: usize) -> Vec<usize> {
        let mut gone: Vec<usize> = crate::step::for_chunks(mine.len(), threads, &mut Vec::new(), || (), |r, _| {
            mine[r].iter().map(|&i| i as usize).filter(|&i| !supported(site(i))).collect::<Vec<usize>>()
        })
        .concat();
        if !gone.is_empty() && let Some(m) = self.map().filter(|m| m.tile == 0)
            && n > 0 && site(n - 1).x >= m.width && self.col(m.width - 1, 0)
        {
            let offworld = partition(n, |i| site(i).x < m.width);
            gone.extend((offworld..n).filter(|&i| !supported(site(i))));
        }
        gone
    }

    /// [`Active::sorted`] in contiguous pieces over `threads` workers, joined in order.
    pub(crate) fn sorted_par(&self, n: usize, site: impl Fn(usize) -> Site + Sync, threads: usize) -> Vec<u32> {
        const PIECE: usize = 16_384;
        match &self.map {
            Some(m) if m.tile != 0 && threads > 1 && n >= 2 * PIECE => {
                let pieces = n.div_ceil(PIECE).min(4 * threads);
                let per = n.div_ceil(pieces);
                crate::step::par_map(pieces, threads, |p| {
                    let r = (p * per).min(n)..((p + 1) * per).min(n);
                    r.filter(|&i| self.has(site(i))).map(|i| i as u32).collect::<Vec<u32>>()
                })
                .concat()
            }
            _ => self.sorted(n, site),
        }
    }

    /// Over any site-sorted list of `n`.
    pub(crate) fn sorted(&self, n: usize, site: impl Fn(usize) -> Site) -> Vec<u32> {
        match &self.map {
            None => (0..n as u32).collect(),
            Some(m) if m.tile == 0 => {
                // A band of x is one run of a site-sorted list.
                let (lo, hi) = m.band(self.k);
                let first = partition(n, |i| site(i).x < lo);
                let end = partition(n, |i| site(i).x < hi);
                (first as u32..end as u32).collect()
            }
            Some(_) => (0..n).filter(|&i| self.has(site(i))).map(|i| i as u32).collect(),
        }
    }

    /// **The slice's stands through the column index** (PLANT-SPREAD G): [`Active::stands`],
    /// read off `cols` (current for `stands`) for a map of tiles, so finding them costs the
    /// slice's own stands and not a pass over the whole list. Bands are one binary search
    /// already, and without an index the pass is made as before.
    pub(crate) fn stands_indexed(&self, stands: &crate::StandStore, cols: Option<&crate::columns::StandColumns>, threads: usize) -> Vec<u32> {
        match (&self.map, cols) {
            (Some(m), Some(c)) if m.tile != 0 && c.dims() == (m.width, m.depth) => {
                let got = c.members(m, self.k);
                debug_assert_eq!(got, self.sorted(stands.len(), |i| stands[i].site), "the index gives the slice the pass gives");
                got
            }
            _ => {
                self.count_stand_scan(stands.len());
                self.sorted_par(stands.len(), |i| stands[i].site, threads)
            }
        }
    }
}

/// **A spread step's structural edits of the stand list** (PLANT-SPREAD C): the edit from the
/// list the crown cache last described ([`Splices`]) and the slice's stands now. Every pass
/// that removes, inserts or rewrites a stand outside its own slice reports it here, so the
/// step's end hands the crowns (and through them every derived cache) the runs that moved,
/// and every phase reads the slice's stands without a pass over the whole list.
#[derive(Clone, Debug)]
pub(crate) struct StandEdits {
    pub(crate) splices: Splices,
    /// SIGHT-PUSH: the same edit without the re-read runs: the removals and insertions only.
    pub(crate) structural: Splices,
    /// The slice's stands now, ascending.
    pub(crate) mine: Vec<u32>,
    act: Active,
    /// PLANT-SPREAD G: the slabs of `x` (inclusive ranges) where a stand was removed or
    /// inserted since the column index last described the list
    /// ([`crate::columns::StandColumns::repair_ranges`]).
    pub(crate) dirty: Vec<(u32, u32)>,
}

impl StandEdits {
    /// The edits of a step of `act` over `stands` as they are now (one pass to find its own).
    #[cfg(test)]
    pub(crate) fn new(act: &Active, stands: &crate::StandStore) -> StandEdits {
        StandEdits::with_mine(act, stands, act.stands(stands))
    }

    /// The edits of a step of `act` over `stands`, whose own stands are `mine` (ascending).
    pub(crate) fn with_mine(act: &Active, stands: &crate::StandStore, mine: Vec<u32>) -> StandEdits {
        StandEdits { splices: Splices::identity(stands.len()), structural: Splices::identity(stands.len()), mine, act: act.clone(), dirty: Vec::new() }
    }

    /// The stands at `gone` (ascending, distinct) were removed; `stands` is the list after.
    pub(crate) fn removed(&mut self, stands: &crate::StandStore, gone: &[usize]) {
        if gone.is_empty() {
            return;
        }
        // A removed stand lay between its neighbours in the list after: its slab of `x` is
        // among theirs (to the world's end when it was the first or the last).
        for (j, &g) in gone.iter().enumerate() {
            let p = g - j;
            let lo = if p > 0 { stands[p - 1].site.x } else { 0 };
            let hi = stands.get(p).map_or(u32::MAX, |s| s.site.x);
            self.dirty.push((lo, hi));
        }
        let n = self.splices.to_len as usize;
        self.splices = self.splices.then(&Splices::removing(n, gone));
        self.structural = self.structural.then(&Splices::removing(n, gone));
        let mut k = 0;
        let mut out = Vec::with_capacity(self.mine.len());
        for &m in &self.mine {
            while k < gone.len() && gone[k] < m as usize {
                k += 1;
            }
            if k < gone.len() && gone[k] == m as usize {
                continue;
            }
            out.push(m - k as u32);
        }
        self.mine = out;
    }

    /// Stands were inserted, landing at `at` (ascending positions in `stands`, which now
    /// holds them).
    pub(crate) fn inserted(&mut self, stands: &crate::StandStore, at: &[usize]) {
        if at.is_empty() {
            return;
        }
        self.splices = self.splices.then(&Splices::inserting(stands.len(), at));
        self.structural = self.structural.then(&Splices::inserting(stands.len(), at));
        self.dirty.extend(at.iter().map(|&p| (stands[p].site.x, stands[p].site.x)));
        // An old position `m` moves up by the insertions landing at or before it.
        let mut k = 0;
        let mut out = Vec::with_capacity(self.mine.len() + at.len());
        let mut born = at.iter().filter(|&&p| self.act.has(stands[p].site)).peekable();
        for &m in &self.mine {
            while k < at.len() && at[k] - k <= m as usize {
                k += 1;
            }
            let now = m + k as u32;
            while let Some(&&p) = born.peek().filter(|&&&p| (p as u32) < now) {
                out.push(p as u32);
                born.next();
            }
            out.push(now);
        }
        out.extend(born.map(|&p| p as u32));
        self.mine = out;
    }

    /// The stands in `runs` (ascending positions now) were rewritten in place: a reader
    /// reads them afresh.
    pub(crate) fn reread(&mut self, runs: impl IntoIterator<Item = std::ops::Range<usize>>) {
        let n = self.splices.to_len as usize;
        let mut runs: Vec<std::ops::Range<usize>> = runs.into_iter().filter(|r| !r.is_empty()).collect();
        if runs.is_empty() {
            return;
        }
        runs.sort_unstable_by_key(|r| r.start);
        self.splices = self.splices.then(&Splices::rereading(n, runs));
    }

    /// The edit so far and its structural part (SIGHT-PUSH), and a fresh one from the list now.
    pub(crate) fn take(&mut self) -> (Splices, Splices) {
        let n = self.splices.to_len as usize;
        (std::mem::replace(&mut self.splices, Splices::identity(n)), std::mem::replace(&mut self.structural, Splices::identity(n)))
    }
}

// ------------------------------------------------------------ Ground membership

/// Site order groups entries by x. Within each occupied x slab, keep consecutive
/// offsets belonging to the same slice together. An edit before the slab changes
/// its starting rank without changing these offsets.
#[derive(Debug)]
struct GroundRuns {
    map: SliceMap,
    /// Nonempty x slabs of each slice, in site order.
    xs: Vec<Vec<usize>>,
    /// Each slab files its half-open (start, end) offsets by slice.
    slabs: Vec<rustc_hash::FxHashMap<u32, Vec<(u32, u32)>>>,
    /// Complete binary tree over x. A subtree's count gives the starting rank
    /// of its right child. Leaf x is at `counts.len() / 2 + x`.
    counts: Vec<usize>,
}

impl GroundRuns {
    fn new(map: &SliceMap) -> Self {
        let width = map.width as usize;
        Self {
            map: map.clone(),
            xs: vec![Vec::new(); map.count() as usize],
            slabs: vec![Default::default(); width],
            counts: vec![0; 2 * width.next_power_of_two()],
        }
    }

    fn refile(&mut self, x: usize, ground: &[Ground]) {
        let slab = &mut self.slabs[x];
        let old = std::mem::take(slab);
        for (i, g) in ground.iter().enumerate() {
            let k = self.map.slice_of(g.site.x, g.site.z);
            let runs = slab.entry(k).or_default();
            let i = i as u32;
            match runs.last_mut() {
                Some((_, end)) if *end == i => *end += 1,
                _ => runs.push((i, i + 1)),
            }
        }
        for k in old.keys().filter(|k| !slab.contains_key(k)) {
            let xs = &mut self.xs[*k as usize];
            xs.remove(xs.binary_search(&x).expect("previously occupied slab"));
        }
        for k in slab.keys().filter(|k| !old.contains_key(k)) {
            let xs = &mut self.xs[*k as usize];
            xs.insert(xs.partition_point(|&v| v < x), x);
        }
    }

    /// Unmarked subtrees have only seen inserts. Equal length therefore proves
    /// that every site there is still in its old position relative to the slab.
    /// Removals mark their path so a same-length remove/insert is repaired too.
    fn sync(&mut self, node: usize, x: std::ops::Range<usize>, ground: &[Ground], probes: &mut u64) {
        if self.counts[node] == ground.len() {
            return;
        }
        self.counts[node] = ground.len();
        if x.len() == 1 {
            *probes += ground.len() as u64;
            self.refile(x.start, ground);
        } else {
            let mid = x.start + x.len() / 2;
            // slice_of clamps out-of-world sites into the last column.
            let at = if mid >= self.map.width as usize { ground.len() } else {
                ground.partition_point(|g| {
                    *probes += 1;
                    (g.site.x as usize) < mid
                })
            };
            self.sync(2 * node, x.start..mid, &ground[..at], probes);
            self.sync(2 * node + 1, mid..x.end, &ground[at..], probes);
        }
    }

    fn members(&self, k: u32) -> (Vec<u32>, usize) {
        let mut out = Vec::new();
        let mut run_count = 0;
        for &x in &self.xs[k as usize] {
            let runs = &self.slabs[x][&k];
            let mut node = self.counts.len() / 2 + x;
            let mut base = 0u32;
            while node > 1 {
                if node % 2 == 1 {
                    base += self.counts[node - 1] as u32;
                }
                node /= 2;
            }
            for &(start, end) in runs {
                out.extend(base + start..base + end);
            }
            run_count += runs.len();
        }
        (out, run_count)
    }
}

/// Owned by the flora. A fresh layer, clone or load builds from its own ground
/// on the first tile slice. Bulk replacement drops the cache at the write site.
#[derive(Debug, Default)]
pub(crate) struct GroundSlices(Option<Box<GroundRuns>>);

impl Clone for GroundSlices {
    fn clone(&self) -> Self { Self::default() }
}

impl GroundSlices {
    pub(crate) fn removed(&mut self, site: Site) {
        if let Some(index) = &mut self.0 {
            let x = site.x.min(index.map.width - 1) as usize;
            let mut node = index.counts.len() / 2 + x;
            while node > 0 && index.counts[node] != usize::MAX {
                index.counts[node] = usize::MAX;
                node /= 2;
            }
        }
    }

    /// Dense indices in site order, the probes to find them, and the nonempty runs read.
    pub(crate) fn select(&mut self, act: &Active, ground: &[Ground]) -> (Vec<u32>, u64, usize) {
        let mut probes = 0;
        let (indices, runs) = match act.map() {
            None => ((0..ground.len() as u32).collect(), usize::from(!ground.is_empty())),
            Some(map) if map.tile == 0 => {
                let (lo, hi) = map.band(act.index());
                let mut start = |x| ground.partition_point(|g| {
                    probes += 1;
                    g.site.x < x
                }) as u32;
                let range = start(lo)..start(hi);
                let runs = usize::from(!range.is_empty());
                (range.collect(), runs)
            }
            Some(map) => {
                // A different layout, wrap or slice count makes a new column table.
                if !self.0.as_ref().is_some_and(|i| Arc::ptr_eq(&i.map.cols, &map.cols)) {
                    self.0 = Some(Box::new(GroundRuns::new(map)));
                }
                let index = self.0.as_mut().unwrap();
                index.sync(1, 0..index.counts.len() / 2, ground, &mut probes);
                index.members(act.index())
            }
        };
        work(|w| {
            w.ground_scanned += probes;
            w.ground_runs += runs as u64;
            w.ground_selected += indices.len() as u64;
        });
        (indices, probes, runs)
    }

    pub(crate) fn members(&mut self, act: &Active, ground: &[Ground]) -> Vec<u32> {
        self.select(act, ground).0
    }
}

/// One phase of the seed check wheel. New and surviving seeds file directly
/// under their slice. The seed bank sorts each due list before the lottery.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SeedBucket {
    whole: Vec<Site>,
    slices: Option<Box<SlicedSeeds>>,
}

#[derive(Debug, PartialEq)]
struct SlicedSeeds {
    map: SliceMap,
    sites: rustc_hash::FxHashMap<u32, Vec<Site>>,
}

impl SeedBucket {
    fn sites(&self) -> impl Iterator<Item = &Site> {
        self.whole.iter().chain(self.slices.iter().flat_map(|s| s.sites.values().flatten()))
    }

    pub(crate) fn push(&mut self, site: Site) {
        if let Some(s) = &mut self.slices {
            s.sites.entry(s.map.slice_of(site.x, site.z)).or_default().push(site);
        } else {
            self.whole.push(site);
        }
    }

    /// PAR-FINISH: the sites [`SeedBucket::take_due`] would hand `act`, or more, appended
    /// to `out` in no particular order; the bucket untouched.
    pub(crate) fn peek_due(&self, act: &Active, out: &mut Vec<Site>) {
        if let Some(s) = &self.slices
            && act.map().is_some_and(|m| Arc::ptr_eq(&m.cols, &s.map.cols))
        {
            out.extend(s.sites.get(&act.index()).into_iter().flatten().copied());
            out.extend(self.whole.iter().copied().filter(|&site| act.has(site)));
            return;
        }
        out.extend(self.sites().copied().filter(|&site| act.has(site)));
    }

    pub(crate) fn take_due(&mut self, act: &Active) -> Vec<Site> {
        if let Some(s) = &mut self.slices
            && act.map().is_some_and(|m| Arc::ptr_eq(&m.cols, &s.map.cols))
        {
            return s.sites.remove(&act.index()).unwrap_or_default();
        }
        // A different map (including stepping whole) must keep every outstanding
        // check, including sites whose empty banks still need their arms cleared.
        if let Some(s) = self.slices.take() {
            self.whole.extend(s.sites.into_values().flatten());
        }
        let pending = std::mem::take(&mut self.whole);
        let Some(map) = act.map() else { return pending };
        if pending.is_empty() { return pending; }
        let mut sites = rustc_hash::FxHashMap::<_, Vec<_>>::default();
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::SeedSitesRefiled, pending.len() as u64);
        for site in pending {
            sites.entry(map.slice_of(site.x, site.z)).or_default().push(site);
        }
        let due = sites.remove(&act.index()).unwrap_or_default();
        self.slices = Some(Box::new(SlicedSeeds { map: map.clone(), sites }));
        due
    }
}

impl Clone for SeedBucket {
    fn clone(&self) -> Self {
        Self { whole: self.sites().copied().collect(), slices: None }
    }
}

#[cfg(test)]
impl<'a> IntoIterator for &'a SeedBucket {
    type Item = &'a Site;
    type IntoIter = Box<dyn Iterator<Item = &'a Site> + 'a>;
    fn into_iter(self) -> Self::IntoIter { Box::new(self.sites()) }
}

cubarium_voxel::heap_struct!(TileRun {});
cubarium_voxel::heap_struct!(SliceMap { runs, table, cols });
cubarium_voxel::heap_struct!(GroundRuns { map, xs, slabs, counts });
cubarium_voxel::heap_struct!(GroundSlices { 0 });
cubarium_voxel::heap_struct!(SlicedSeeds { map, sites });
cubarium_voxel::heap_struct!(SeedBucket { whole, slices });

/// **What a plant step's whole-list passes cost, by count** (PLANT-SPREAD G, an audit's
/// evidence): per thread, since the last [`take_spread_work`]. Measurement only; nothing
/// reads it to decide anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpreadWork {
    /// Stand entries scanned to find a slice's own.
    pub membership_scanned: u64,
    /// Ground entries read while building or repairing slice membership (including split searches).
    pub ground_scanned: u64,
    /// Nonempty ground runs read from the slice index.
    pub ground_runs: u64,
    /// Ground entries in the selected tile runs.
    pub ground_selected: u64,
    /// Column index builds from the whole list, and the stands those builds filed.
    pub column_builds: u64,
    pub column_build_stands: u64,
    /// Column index slabs rebuilt by repairs, and the stands they refiled.
    pub column_slabs_rebuilt: u64,
    pub column_repair_stands: u64,
    /// Reach index: patches by splices, the entries they wrote (kept and new) and the dense
    /// map's entries; whole builds and their entries.
    pub reach_patches: u64,
    pub reach_patch_entries: u64,
    pub reach_patch_map: u64,
    /// Slot offsets recorded in the root slab after a birth or death.
    pub reach_slot_offsets: u64,
    pub reach_builds: u64,
    pub reach_build_entries: u64,
    /// Crowns moved or recomputed by splice refreshes.
    pub crowns_moved: u64,
    /// GC-SLICE, the ground-cover field: cells a plant step grew, and the world ticks those
    /// steps covered summed over the cells (each cell's `dt` in ticks).
    pub field_cells_stepped: u64,
    pub field_cell_ticks: u64,
    /// Field stocks whose root-access weights were computed afresh, and the entries written.
    pub field_access_rebuilt: u64,
    pub field_access_entries: u64,
    /// Bytes the field's index lists moved to make room or close a gap (a cell or seed
    /// record itself never moves but by one swap).
    pub field_index_bytes_moved: u64,
    /// Field cells and seed entries whose slice filing was built from the whole field (a
    /// new slice map), and whole-field reads a step made for want of a filing.
    pub field_filed: u64,
    pub field_scanned: u64,
}

thread_local! {
    static WORK: std::cell::Cell<SpreadWork> = const { std::cell::Cell::new(SpreadWork {
        membership_scanned: 0,
        ground_scanned: 0,
        ground_selected: 0,
        ground_runs: 0,
        column_builds: 0,
        column_build_stands: 0,
        column_slabs_rebuilt: 0,
        column_repair_stands: 0,
        reach_patches: 0,
        reach_patch_entries: 0,
        reach_patch_map: 0,
        reach_slot_offsets: 0,
        reach_builds: 0,
        reach_build_entries: 0,
        crowns_moved: 0,
        field_cells_stepped: 0,
        field_cell_ticks: 0,
        field_access_rebuilt: 0,
        field_access_entries: 0,
        field_index_bytes_moved: 0,
        field_filed: 0,
        field_scanned: 0,
    }) };
}

/// Add to this thread's [`SpreadWork`].
#[inline]
pub(crate) fn work(f: impl FnOnce(&mut SpreadWork)) {
    WORK.with(|w| {
        let mut v = w.get();
        f(&mut v);
        w.set(v);
    });
}

/// This thread's [`SpreadWork`] since the last call, and a fresh count from now.
#[doc(hidden)]
pub fn take_spread_work() -> SpreadWork {
    WORK.with(|w| w.take())
}

// ------------------------------------------------------------ PLANT-SPREAD F: the ground's list

thread_local! {
    /// The ground sites a spread step's part wrote outside its own slice's entries, or
    /// whose entry it added ([`ground_mark`]); `None` when no spread step is listing on this
    /// thread.
    static GROUND_MARKS: std::cell::RefCell<Option<Vec<Site>>> = const { std::cell::RefCell::new(None) };
}

/// **A ground entry a spread step moved** (PLANT-SPREAD F): its stocks or its arrival,
/// noted by the few functions every such write goes through ([`crate::step::provisioned_slot`],
/// the ground slot, the litter deposit, a saprotroph's withdrawal). Nothing outside a
/// listing part ([`GroundListing`]), and nothing on another thread: the parallel passes
/// write only the slice's own entries, which the step lists whole.
#[inline]
pub(crate) fn ground_mark(site: Site) {
    GROUND_MARKS.with(|m| {
        if let Some(v) = m.borrow_mut().as_mut() {
            v.push(site);
        }
    });
}

/// One part of a spread step listing its ground moves on this thread: begun on entry, the
/// marks taken by [`GroundListing::end`] (or dropped with it).
pub(crate) struct GroundListing(bool);

impl GroundListing {
    /// Listing when `on` (a spread step), else nothing.
    pub(crate) fn begin(on: bool) -> GroundListing {
        if on {
            GROUND_MARKS.with(|m| *m.borrow_mut() = Some(Vec::new()));
        }
        GroundListing(on)
    }

    /// The marks this part made.
    pub(crate) fn end(self) -> Vec<Site> {
        let marks = if self.0 { GROUND_MARKS.with(|m| m.borrow_mut().take()).unwrap_or_default() } else { Vec::new() };
        std::mem::forget(self);
        marks
    }
}

impl Drop for GroundListing {
    fn drop(&mut self) {
        if self.0 {
            GROUND_MARKS.with(|m| *m.borrow_mut() = None);
        }
    }
}

/// [`StandEdits::removed`] when a spread step is tracking; `stands` is the list after.
pub(crate) fn removed(edits: &mut Option<StandEdits>, stands: &crate::StandStore, gone: &[usize]) {
    if let Some(e) = edits {
        e.removed(stands, gone);
    }
}

/// [`StandEdits::inserted`] when a spread step is tracking.
pub(crate) fn inserted(edits: &mut Option<StandEdits>, stands: &crate::StandStore, at: &[usize]) {
    if let Some(e) = edits {
        e.inserted(stands, at);
    }
}

/// [`StandEdits::reread`] when a spread step is tracking.
pub(crate) fn reread(edits: &mut Option<StandEdits>, runs: impl IntoIterator<Item = std::ops::Range<usize>>) {
    if let Some(e) = edits {
        e.reread(runs);
    }
}

/// The stands a step of `act` covers: the tracked list when there is one, else one pass.
pub(crate) fn mine(act: &Active, edits: &Option<StandEdits>, stands: &crate::StandStore) -> Vec<u32> {
    match edits {
        Some(e) if !act.is_all() => {
            debug_assert_eq!(e.splices.to_len as usize, stands.len(), "every edit tracked");
            e.mine.clone()
        }
        _ => act.stands(stands),
    }
}

fn partition(n: usize, below: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if below(mid) { lo = mid + 1 } else { hi = mid }
    }
    lo
}

/// The slices a config spreads over at 1x: `plant_slices`, at least 1 and at most `step_every`.
/// The ground-cover field ([`FloraConfig::groundcover_field`]) is spread with the rest
/// (GC-SLICE): its cells step with their own column's slice.
pub(crate) fn slices_of(config: &FloraConfig) -> u32 {
    Schedule::of(config, PlaySpeed::One).slices
}

impl FloraConfig {
    /// The slices the plant step spreads over (PLANT-SPREAD): 1 for the whole step.
    pub fn spread_slices(&self) -> u32 {
        slices_of(self)
    }
}

/// On a reslice the ground clock takes the largest elapsed count among its
/// source columns. The field accounts for fresher columns in `owe_reslice`.
/// Stands and rooted vines measure elapsed time from their own last visit.
pub(crate) fn carry_since(old: &SliceMap, old_since: &[u32], new: &SliceMap) -> Vec<u32> {
    let stalest = old_since.iter().copied().max().unwrap_or(0);
    let mut out: Vec<Option<u32>> = vec![None; new.count() as usize];
    for x in 0..new.width {
        for z in 0..new.depth {
            let c = old_since.get(old.slice_of(x, z) as usize).copied().unwrap_or(stalest);
            let j = &mut out[new.slice_of(x, z) as usize];
            *j = Some(j.map_or(c, |n| n.max(c)));
        }
    }
    out.into_iter().map(|n| n.unwrap_or(stalest)).collect()
}

/// The slice due on world tick `world_tick`, if any: slice `k` steps on the ticks with
/// `tick mod step_every = ⌊k · step_every / slices⌋`, so with one slice the whole step
/// keeps today's tick (a multiple of `step_every`).
pub(crate) fn due(world_tick: u64, step_every: u32, slices: u32) -> Option<u32> {
    let every = u64::from(step_every.max(1));
    let slices = u64::from(slices.clamp(1, step_every.max(1)));
    let slot = world_tick % every;
    // The smallest k with ⌊k·E/S⌋ >= slot, then whether it lands on slot exactly.
    let k = (slot * slices).div_ceil(every);
    (k < slices && k * every / slices == slot).then_some(k as u32)
}

/// One slice's share of the layer, for a study ([`crate::Flora::spread_census`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct SliceCensus {
    pub slice: u32,
    /// Its stands, and the contiguous index runs they make in the stand list.
    pub stands: usize,
    pub stand_runs: usize,
    /// Its ground entries and their runs.
    pub ground: usize,
    pub ground_runs: usize,
}

impl crate::Flora {
    /// **How the spread cuts this layer** (PLANT-SPREAD study): per slice of the config's
    /// map over `world`, its stands and ground and how many contiguous index runs each is,
    /// and the seconds one pass of finding every slice's stands and ground took.
    pub fn spread_census(&self, world: &cubarium_voxel::World) -> (Vec<SliceCensus>, f64) {
        let Schedule { slices, tile, .. } = self.schedule;
        let map = SliceMap::new(slices, tile, world.config().wrap());
        let t = std::time::Instant::now();
        let mut ground = GroundSlices::default();
        let out = (0..slices)
            .map(|k| {
                let act = Active { map: Some(map.clone()), k };
                let s = act.stands(&self.stands);
                let g = ground.members(&act, &self.ground);
                SliceCensus {
                    slice: k,
                    stands: s.len(),
                    stand_runs: crate::step::runs(&s).len(),
                    ground: g.len(),
                    ground_runs: crate::step::runs(&g).len(),
                }
            })
            .collect();
        (out, t.elapsed().as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(width: u32, depth: u32, wrap_z: bool) -> cubarium_voxel::Wrap {
        cubarium_voxel::Wrap { width, depth, wrap_z }
    }

    /// Every slice steps exactly once in any `step_every` consecutive ticks, and one slice
    /// is today's clock.
    #[test]
    fn each_slice_is_due_once_per_clock_and_one_slice_is_the_whole_clock() {
        for every in [1u32, 4, 7, 40] {
            for slices in [1u32, 2, 3, every, every + 5] {
                let n = slices.clamp(1, every);
                for start in 0..u64::from(every) {
                    let mut seen = vec![0u32; n as usize];
                    for t in start..start + u64::from(every) {
                        if let Some(k) = due(t, every, slices) {
                            seen[k as usize] += 1;
                        }
                    }
                    assert!(seen.iter().all(|&c| c == 1), "every {every} slices {slices} from {start}: {seen:?}");
                }
                if n == 1 {
                    for t in 0..3 * u64::from(every) {
                        assert_eq!(due(t, every, slices).is_some(), t % u64::from(every) == 0);
                    }
                }
            }
        }
    }

    /// Tiles are dealt evenly; bands are contiguous in `x` and partition the columns.
    #[test]
    fn tiles_are_dealt_evenly_and_bands_partition_x() {
        let m = SliceMap::new(6, 5, wrap(37, 23, true));
        let mut tiles = vec![0u32; 6];
        for t in m.table.iter() {
            tiles[*t as usize] += 1;
        }
        let (lo, hi) = (tiles.iter().min().unwrap(), tiles.iter().max().unwrap());
        assert!(hi - lo <= 1, "tiles per slice {tiles:?}");
        for z in 0..23 {
            for x in 0..37 {
                assert_eq!(m.slice_of(x, z), u32::from(m.table[((z / 5) * m.tiles_x + x / 5) as usize]));
            }
        }
        let b = SliceMap::new(5, 0, wrap(37, 4, false));
        let mut last = 0;
        for x in 0..37 {
            let k = b.slice_of(x, 0);
            assert!(k >= last && k < 5);
            let (lo, hi) = b.band(k);
            assert!(lo <= x && x < hi, "x {x} in band {k} = [{lo}, {hi})");
            last = k;
        }
        assert_eq!(last, 4);
    }

    /// [`Active::near`] is the brute-force search of the square, wrapped as the world wraps.
    #[test]
    fn near_is_the_square_search() {
        for (tile, wrap_z) in [(5u32, true), (5, false), (0, true), (0, false), (4, true)] {
            let (w, d) = (37u32, 23u32);
            let m = SliceMap::new(6, tile, wrap(w, d, wrap_z));
            for k in 0..6 {
                let act = Active::slice(m.clone(), k);
                for z in (0..d).step_by(3) {
                    for x in (0..w).step_by(2) {
                        for reach in [0i64, 1, 3, 7, 20] {
                            let mut brute = false;
                            for dz in -reach..=reach {
                                let zz = i64::from(z) + dz;
                                let zz = if wrap_z { zz.rem_euclid(i64::from(d)) } else if zz < 0 || zz >= i64::from(d) { continue } else { zz };
                                for dx in -reach..=reach {
                                    let xx = (i64::from(x) + dx).rem_euclid(i64::from(w));
                                    brute |= m.slice_of(xx as u32, zz as u32) == k;
                                }
                            }
                            let site = Site { x, y: 0, z };
                            assert_eq!(act.near(site, reach), brute, "tile {tile} wrap_z {wrap_z} k {k} ({x}, {z}) reach {reach}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ground_runs_survive_balanced_edits_and_shifted_slabs() {
        let map = SliceMap::new(5, 2, wrap(17, 13, true));
        let mut flora = crate::Flora::new(FloraConfig::default());
        let site = |x, y, z| Site { x, y, z };
        let check = |f: &mut crate::Flora, m: &SliceMap| {
            for k in 0..m.count() {
                let act = Active::slice(m.clone(), k);
                let expected = act.sorted(f.ground.len(), |i| f.ground[i].site);
                assert_eq!(f.ground_slices.members(&act, &f.ground), expected);
            }
        };
        flora.expose(&[site(0, 1, 9), site(2, 1, 2), site(2, 2, 0), site(16, 0, 1), site(19, 1, 15)]);
        check(&mut flora, &map);
        take_spread_work();
        check(&mut flora, &map);
        let w = take_spread_work();
        assert_eq!(w.ground_scanned, 0, "unchanged slabs need no ground reads");
        assert_eq!(w.ground_selected, flora.ground.len() as u64);
        assert!(w.ground_runs <= w.ground_selected);

        // Same total and same count within x=2, but a different tile and row.
        flora.excavate(site(2, 1, 2));
        let z = (0..map.depth).find(|&z| map.slice_of(2, z) != map.slice_of(2, 2)).unwrap();
        flora.expose(&[site(2, 0, z)]);
        check(&mut flora, &map);
        // Empty an entire slab, move a later slab, and insert outside the map.
        flora.excavate(site(0, 1, 9));
        flora.expose(&[site(1, 0, 2), site(18, 1, 4)]);
        check(&mut flora, &map);
        let mut other = flora.clone();
        other.excavate(site(16, 0, 1));
        check(&mut other, &map);
        check(&mut flora, &SliceMap::new(7, 3, wrap(11, 7, false)));
    }

    #[test]
    fn band_pruning_includes_offworld_deposits_only_after_an_unsupported_member() {
        let map = SliceMap::new(2, 0, wrap(4, 2, false));
        let ground: Vec<_> = [0, 2, 3, 7].map(|x| Ground::new(Site { x, y: 0, z: 0 }, 0.0)).into();
        let mut cache = GroundSlices::default();
        for k in 0..2 {
            let act = Active::slice(map.clone(), k);
            let mine = cache.members(&act, &ground);
            let unsupported = |xs: &[u32]| act.unsupported(&mine, ground.len(),
                |i| ground[i].site, |s| !xs.contains(&s.x));
            assert!(unsupported(&[7]).is_empty());
            if k == 0 {
                assert_eq!(unsupported(&[0, 3, 7]), [0]);
            } else {
                assert_eq!(unsupported(&[0, 3, 7]), [2, 3]);
            }
        }
    }

    #[test]
    fn one_insert_refiles_only_the_changed_slab() {
        let map = SliceMap::new(4, 4, wrap(64, 32, false));
        let act = Active::slice(map, 0);
        let mut ground: Vec<_> = (0..64).flat_map(|x| (0..32).map(move |z|
            Ground::new(Site { x, y: 0, z }, 0.0))).collect();
        let mut cache = GroundSlices::default();
        cache.members(&act, &ground);
        take_spread_work();
        let site = Site { x: 15, y: 1, z: 5 };
        ground.insert(ground.partition_point(|g| g.site < site), Ground::new(site, 0.0));
        assert_eq!(cache.members(&act, &ground), act.sorted(ground.len(), |i| ground[i].site));
        let probes = take_spread_work().ground_scanned as usize;
        assert!(probes >= 33 && probes < ground.len(), "changed slab and its split searches: {probes}");
    }

    #[test]
    fn pending_seed_checks_survive_new_arrivals_cloning_and_retiling() {
        let map = SliceMap::new(4, 2, wrap(11, 9, true));
        let sites: Vec<Site> = (0..10).map(|x| Site { x, y: 1, z: 7 - x % 8 }).collect();
        let mut bucket = SeedBucket::default();
        for &s in &sites { bucket.push(s); }
        let first = Active::slice(map.clone(), 1);
        let mut left = sites.clone();
        let check = |b: &mut SeedBucket, act: &Active, left: &mut Vec<Site>| {
            let (mut expected, rest) = std::mem::take(left).into_iter().partition::<Vec<_>, _>(|s| act.has(*s));
            *left = rest;
            let mut actual = b.take_due(act);
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(actual, expected);
        };
        check(&mut bucket, &first, &mut left);
        for &s in &sites { bucket.push(s); left.push(s); }
        let mut clone = bucket.clone();
        check(&mut clone, &Active::all(), &mut left.clone());
        check(&mut bucket, &Active::slice(map, 0), &mut left);
        let map = SliceMap::new(3, 0, wrap(11, 9, true));
        for k in 0..3 { check(&mut bucket, &Active::slice(map.clone(), k), &mut left); }
        assert!(left.is_empty());
    }

    /// The lists are the slice's members, ascending, for bands (one run) and tiles alike.
    #[test]
    fn the_lists_are_the_slice() {
        let mut sites: Vec<Site> = (0..37u32).flat_map(|x| (0..3u32).flat_map(move |y| (0..23u32).map(move |z| Site { x, y, z }))).collect();
        sites.sort();
        let ground: Vec<_> = sites.iter().map(|&s| Ground::new(s, 0.0)).collect();
        for tile in [0u32, 4] {
            let m = SliceMap::new(6, tile, wrap(37, 23, true));
            let mut covered = 0;
            for k in 0..6 {
                let act = Active::slice(m.clone(), k);
                let got = act.sorted(sites.len(), |i| sites[i]);
                let want: Vec<u32> = (0..sites.len()).filter(|&i| act.has(sites[i])).map(|i| i as u32).collect();
                assert_eq!(got, want, "tile {tile} slice {k}");
                assert_eq!(act.ground(&ground), want, "ground tile {tile} slice {k}");
                covered += got.len();
            }
            assert_eq!(covered, sites.len(), "every site in exactly one slice");
        }
        assert_eq!(Active::all().sorted(5, |i| sites[i]), vec![0, 1, 2, 3, 4]);
    }

    fn clocks(every: u32, e2: u32, e3: u32, slices: u32) -> [Schedule; 3] {
        let c = FloraConfig { step_every: every, step_every_2x: e2, step_every_3x: e3, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
        [PlaySpeed::One, PlaySpeed::Two, PlaySpeed::Three].map(|s| Schedule::of(&c, s))
    }

    /// CLOCK-3X: the slices follow the period, so a tick carries the same share of the
    /// plants at every speed. Hand-worked: 40 slices over 40 ticks is one slice a tick, so 120
    /// ticks take 120; 20 over 40 is one every other tick, so 120 take 60.
    #[test]
    fn slices_scale_with_the_speeds_period() {
        let slices = |c: [Schedule; 3]| c.map(|s| (s.every, s.slices));
        assert_eq!(slices(clocks(40, 40, 120, 40)), [(40, 40), (40, 40), (120, 120)]);
        assert_eq!(slices(clocks(40, 60, 120, 20)), [(40, 20), (60, 30), (120, 60)]);
        // Shorter periods scale down: 40 over 40 at a period of 10 is 10.
        assert_eq!(slices(clocks(40, 10, 20, 40)), [(40, 40), (10, 10), (20, 20)]);
        // Rounded to nearest: 3 · 6 / 4 = 4.5 -> 5; 3 · 5 / 4 = 3.75 -> 4; 3 · 2 / 4 = 1.5 -> 2.
        assert_eq!(slices(clocks(4, 6, 5, 3)), [(4, 3), (6, 5), (5, 4)]);
        assert_eq!(slices(clocks(4, 2, 2, 3)), [(4, 3), (2, 2), (2, 2)]);
        // A 1x count over its period counts as the period, then scales: one slice a tick.
        assert_eq!(slices(clocks(4, 8, 12, 50)), [(4, 4), (8, 8), (12, 12)]);
        // A share that rounds below one slice still steps: at least 1, at most the period.
        assert_eq!(slices(clocks(100, 1, 3, 2)), [(100, 2), (1, 1), (3, 1)]);
        // 1 is the whole step at every speed.
        assert_eq!(slices(clocks(40, 80, 120, 1)), [(40, 1), (80, 1), (120, 1)]);
        // Equal periods: the 1x count unchanged.
        for n in [1, 2, 7, 40, 41, 500] {
            let c = clocks(40, 40, 40, n);
            assert!(c.iter().all(|s| s.slices == n.clamp(1, 40)), "{n} slices at equal periods: {c:?}");
        }
    }

    /// At 3x with period 120 and 40 slices at 1x (period 40), some slice is due on every tick,
    /// as at 1x: no tick in a run of three periods goes without plant work.
    #[test]
    fn at_three_x_some_slice_is_due_on_every_tick() {
        let [one, _, three] = clocks(40, 40, 120, 40);
        for s in [one, three] {
            let idle: Vec<u64> = (0..3 * u64::from(s.every)).filter(|&t| due(t, s.every, s.slices).is_none()).collect();
            assert!(idle.is_empty(), "{s:?}: no slice due on ticks {idle:?}");
        }
    }
}
