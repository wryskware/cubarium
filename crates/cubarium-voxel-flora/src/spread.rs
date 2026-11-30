//! **The plant step spread over its clock** (PLANT-SPREAD, 2026-11-02).
//!
//! The plant layer steps once every [`FloraConfig::step_every`] world ticks. Stepped whole,
//! that one tick carried every stand's work (0.2–0.3 s on a grown 512² world) and the app
//! froze on it. Spread, the world's columns are split into [`FloraConfig::plant_slices`]
//! **slices** and each tick of the clock steps one slice: its stands, ground, the vines rooted
//! in it (with every face they own, PLANT-SPREAD F) and field cells, with the full step's `dt` (each slice keeps its own count of ticks since it
//! last stepped, [`Flora::slice_since`]). Every site still steps once per `step_every`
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
use crate::{FloraConfig, Ground, Site, Stand};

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

    /// The x ranges containing this slice and their ordered z runs, shared by the
    /// stand and ground lookups. Empty tiles cost nothing on a slice tick.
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
    pub(crate) fn stands(&self, stands: &[Stand]) -> Vec<u32> {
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

    /// The live ground list is already an index ordered by (x, y, z). Jump to the
    /// active x tiles, then select their z runs within each occupied (x, y) row.
    /// Inserts, removes and bulk replacements are visible on the very next read.
    pub(crate) fn ground(&self, ground: &[Ground]) -> Vec<u32> {
        let Some(map) = self.map().filter(|m| m.tile != 0) else {
            return self.sorted(ground.len(), |i| ground[i].site);
        };
        let mut probes = 0u64;
        let mut out = Vec::new();
        for (xs, runs) in map.z_runs(self.k) {
            let mut row = ground.partition_point(|g| { probes += 1; g.site.x < xs.start });
            while let Some(first) = ground.get(row) {
                probes += 1;
                let Site { x, y, .. } = first.site;
                if x.min(map.width - 1) >= xs.end { break; }
                let len = ground[row..].partition_point(|g| {
                    probes += 1;
                    (g.site.x, g.site.y) == (x, y)
                });
                let line = &ground[row..row + len];
                for &TileRun { z0, z1, .. } in runs {
                    let lo = line.partition_point(|g| { probes += 1; g.site.z < z0 });
                    let hi = if z1 == map.depth { len } else {
                        lo + line[lo..].partition_point(|g| { probes += 1; g.site.z < z1 })
                    };
                    out.extend((row + lo) as u32..(row + hi) as u32);
                }
                row += len;
            }
        }
        work(|w| {
            w.ground_scanned += probes;
            w.ground_selected += out.len() as u64;
        });
        out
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
    pub(crate) fn stands_indexed(&self, stands: &[Stand], cols: Option<&crate::columns::StandColumns>, threads: usize) -> Vec<u32> {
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
    pub(crate) fn new(act: &Active, stands: &[Stand]) -> StandEdits {
        StandEdits::with_mine(act, stands, act.stands(stands))
    }

    /// The edits of a step of `act` over `stands`, whose own stands are `mine` (ascending).
    pub(crate) fn with_mine(act: &Active, stands: &[Stand], mine: Vec<u32>) -> StandEdits {
        StandEdits { splices: Splices::identity(stands.len()), mine, act: act.clone(), dirty: Vec::new() }
    }

    /// The stands at `gone` (ascending, distinct) were removed; `stands` is the list after.
    pub(crate) fn removed(&mut self, stands: &[Stand], gone: &[usize]) {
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
    pub(crate) fn inserted(&mut self, stands: &[Stand], at: &[usize]) {
        if at.is_empty() {
            return;
        }
        self.splices = self.splices.then(&Splices::inserting(stands.len(), at));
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

    /// The edit so far, and a fresh one from the list now.
    pub(crate) fn take(&mut self) -> Splices {
        let n = self.splices.to_len as usize;
        std::mem::replace(&mut self.splices, Splices::identity(n))
    }
}

// ------------------------------------------------------------ PLANT-SPREAD G: the work counts

/// **What a plant step's whole-list passes cost, by count** (PLANT-SPREAD G, an audit's
/// evidence): per thread, since the last [`take_spread_work`]. Measurement only; nothing
/// reads it to decide anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpreadWork {
    /// Stand entries scanned to find a slice's own.
    pub membership_scanned: u64,
    /// Ground sites probed to locate active runs (including repeated binary-search probes).
    pub ground_scanned: u64,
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
}

thread_local! {
    static WORK: std::cell::Cell<SpreadWork> = const { std::cell::Cell::new(SpreadWork {
        membership_scanned: 0,
        ground_scanned: 0,
        ground_selected: 0,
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
pub(crate) fn removed(edits: &mut Option<StandEdits>, stands: &[Stand], gone: &[usize]) {
    if let Some(e) = edits {
        e.removed(stands, gone);
    }
}

/// [`StandEdits::inserted`] when a spread step is tracking.
pub(crate) fn inserted(edits: &mut Option<StandEdits>, stands: &[Stand], at: &[usize]) {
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
pub(crate) fn mine(act: &Active, edits: &Option<StandEdits>, stands: &[Stand]) -> Vec<u32> {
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

/// The slices a config spreads over: `plant_slices`, at least 1 and at most `step_every`.
///
/// The ground-cover field ([`FloraConfig::groundcover_field`]) is not spread yet: a layer
/// running it steps whole.
pub(crate) fn slices_of(config: &FloraConfig) -> u32 {
    if config.groundcover_field {
        return 1;
    }
    config.plant_slices.clamp(1, config.step_every.max(1))
}

impl FloraConfig {
    /// The slices the plant step spreads over (PLANT-SPREAD): 1 for the whole step.
    pub fn spread_slices(&self) -> u32 {
        slices_of(self)
    }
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
        let slices = slices_of(&self.config);
        let map = SliceMap::new(slices, self.config.plant_slice_tile, world.config().wrap());
        let t = std::time::Instant::now();
        let out = (0..slices)
            .map(|k| {
                let act = Active { map: Some(map.clone()), k };
                let s = act.stands(&self.stands);
                let g = act.ground(&self.ground);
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
}
