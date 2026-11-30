//! **The overlapped tick's water lend** (`cubarium-voxel-sim`'s `LaggedWorld`,
//! `design/handoffs/voxel-phase-overlap-2026-09-24.md`). Execution only.
//!
//! At the start of an overlapped tick the live world's free water and soil buckets are
//! swapped into a read copy, which the plants and animals then read; the live world is left
//! with the copy's buffers, which hold the water as it stood one tick earlier, and its water
//! leg copies the new values back before it steps. Only cells that can differ need copying:
//!
//! - **free** water is non-zero only in wet cells, so a cell whose free water can differ
//!   was wet one tick ago or is wet now — the live world's wet row masks, then and now;
//! - **pore** water is the soil buckets ([`crate::soil`]), a few numbers per soil run, and
//!   is copied back whole.
//!
//! Anything the lend cannot vouch for — the first lend, a tick skipped (a chained tick in
//! between), a terrain change the change record cannot list, or sets stored as member lists
//! rather than row masks — copies the free water whole. Tall worlds use multiple mask words
//! per column.
//!
//! **Terrain** travels by the change record (TERRAIN-EDITS, [`crate::edit_log`]): a lend after
//! a dig patches only the edited cells' solid bits in the read copy (and shares
//! the live world's material grid and sky memo), and the edited cells join the
//! restore's rows, so the partial restore stays valid across the edit. A record that cannot
//! say what changed copies the solid bits whole. Terrain edits detach the shared material grid.

use crate::World;

/// What [`World::restore_water_from`] keeps between overlapped ticks, owned beside the
/// read copy.
///
/// **WATER-COPY.** The lend brings the read copy's wet set up to the live world's by writing
/// only the mask words that differ, and in the same pass records the union of the two, the
/// rows the restore must copy, and which columns hold any. The read copy's wet set before
/// the lend describes exactly the buffer the swap hands the live world (it was copied with
/// that buffer one lend earlier and a read copy is never stepped), so it is the "then" of
/// the restore; the live world's is the "now". The restore lays those columns out by plane
/// (a counting sort) and copies each plane's listed cells, so it visits the wet columns,
/// not every column of every plane holding water. Nothing here is saved: every buffer is
/// rebuilt by the next lend, and any lend that cannot vouch for the read copy's wet set
/// copies everything.
#[derive(Clone, Debug, Default)]
pub struct WaterLend {
    /// Per column word: the read copy's wet rows before this lend or the live world's at it,
    /// and then the cells the terrain edits touched. The restore copies these cells.
    rows: Vec<u128>,
    /// The columns whose `rows` hold any row, ascending (edited columns appended).
    columns: Vec<u32>,
    /// Counting-sort scratch for the restore: where each plane's columns start in `cells`
    /// (one entry past the last plane), a fill cursor per plane, and the columns by plane.
    starts: Vec<u32>,
    cursor: Vec<u32>,
    cells: Vec<u32>,
    /// `(tick, terrain_version)` of the live world at the last lend.
    last: Option<(u64, u64)>,
    /// The cells the terrain edits since the last lend touched: the restore copies them too.
    edited: Vec<u32>,
    /// The runtime identity of the live world at the last lend: edits are copied cell by
    /// cell only into a read copy of the same world.
    world: Option<u64>,
    /// Whether the restore this lend set up may copy only what can have changed.
    partial: bool,
}

impl World {
    /// **The start of an overlapped tick**: make this world, a **read copy**, read exactly
    /// as `live` does through a [`crate::VoxelView`] — without copying the water. `live`'s
    /// free and pore arrays are **swapped** in, which costs nothing, and every other field
    /// a view reads is copied: the stores, the clock, the ledger, the named cells, the wet
    /// set, and — when `terrain_version` says it moved — the terrain with its solid-column
    /// mask and edit log. That
    /// is the trust flora's sky cache already places in `terrain_version`.
    ///
    /// `live` is left holding this copy's **stale** water until
    /// [`World::restore_water_from`] copies it back with the same `lend`: the overlapped
    /// tick does that first thing on its water leg, so the copy runs beside the plants and
    /// animals rather than ahead of both. Nothing may read `live` in between. `live`'s
    /// active sets must be current (the tick's `begin` sees to it). The water phases'
    /// caches stay with `live`, where they still describe its water once it is restored;
    /// a read copy is for readers, and stepping or commanding one is a bug.
    pub fn take_readable_from(&mut self, live: &mut World, lend: &mut WaterLend) {
        let moved = self.terrain_version != live.terrain_version
            || self.material.len() != live.material.len();
        // The edits since this copy's terrain, when the record still holds them all and the
        // copy is of this world's shape: copied cell by cell instead of whole.
        lend.edited.clear();
        let mut local = false;
        #[cfg(feature = "profile")]
        let mut _reader_timer = moved.then(|| crate::profile::reader_timer(crate::profile::Reader::ReadCopy));
        let same_world = lend.world == Some(live.sky_memo.id());
        lend.world = Some(live.sky_memo.id());
        if moved
            && same_world
            && self.material.len() == live.material.len()
            && self.solid.bits.len() == live.solid.bits.len()
            && self.config.width == live.config.width
            && let Some(edits) = live.solid_log.edits_since(self.terrain_version, live.terrain_version)
        {
            let edits: Vec<crate::edit_log::Edit> = edits.collect();
            for e in &edits {
                let i = e.cell as usize;
                self.solid.set(&live.config, i, e.now);
                lend.edited.push(e.cell);
            }
            local = true;
        }
        let terrain = moved && !local;
        // The read copy's wet set can stand for the buffer it is about to hand back only in a
        // world of the same shape.
        let same_shape = self.config.width == live.config.width
            && self.config.height == live.config.height
            && self.config.depth == live.config.depth;
        #[cfg(feature = "profile")]
        if terrain && let Some(t) = _reader_timer.as_mut() {
            t.whole();
        }
        self.config.clone_from(&live.config);
        self.aquifer_m3 = live.aquifer_m3;
        self.atmosphere_m3 = live.atmosphere_m3;
        self.weather.clone_from(&live.weather);
        self.outlet_open = live.outlet_open;
        self.tick = live.tick;
        self.terrain_version = live.terrain_version;
        self.sky_memo.share_from(&live.sky_memo);
        self.material.clone_from(&live.material);
        self.ledger.clone_from(&live.ledger);
        self.outlet_cell = live.outlet_cell;
        self.spring_cell = live.spring_cell;
        self.lake_drain.clone_from(&live.lake_drain);
        self.lake_datum_y = live.lake_datum_y;
        if terrain {
            // The bits and the doors' open bits (DOOR-ROUTE); the material is shared above.
            self.solid.copy_from(&live.solid);
        }
        if moved || self.solid_log.version() != live.solid_log.version() {
            self.solid_log.clone_from(&live.solid_log);
        }
        #[cfg(feature = "profile")]
        drop(_reader_timer);
        // The lend: partial only one tick after the last, on unchanged terrain or terrain
        // whose edits the record listed (their cells join the restore), with clean row masks
        // of one shape on both sides.
        let key = (live.tick, live.terrain_version);
        let follows = lend.last.is_some_and(|(t, v)| t + 1 == key.0 && (v == key.1 || local));
        lend.last = Some(key);
        lend.partial = false;
        lend.rows.clear();
        lend.columns.clear();
        // The wet set describes the free water swapped in below, so it travels with it: a
        // view of this copy answers `wet_cells` for the water it holds, not the water of
        // the tick it was cloned on.
        let cells = live.config.cells();
        let words = (live.config.height as usize).div_ceil(crate::world::MASK_ROWS);
        let delta = live.wet.len() as isize - self.wet.len() as isize;
        let masks = follows
            && same_shape
            && words > 0
            && !live.wet.needs_rebuild(cells)
            && !self.wet.needs_rebuild(cells);
        match (masks, live.wet.columns(), self.wet.columns_mut()) {
            (true, Some(now), Some(then)) if now.len() == then.len() && now.len() % words == 0 => {
                lend.rows.resize(now.len(), 0);
                #[cfg(feature = "profile")]
                let mut written = 0u64;
                let columns = then
                    .chunks_exact_mut(words)
                    .zip(now.chunks_exact(words))
                    .zip(lend.rows.chunks_exact_mut(words));
                for (c, ((then, now), rows)) in columns.enumerate() {
                    let mut any = 0u128;
                    for ((t, &n), r) in then.iter_mut().zip(now).zip(rows) {
                        *r = *t | n;
                        any |= *r;
                        if *t != n {
                            *t = n;
                            #[cfg(feature = "profile")]
                            {
                                written += 1;
                            }
                        }
                    }
                    if any != 0 {
                        lend.columns.push(c as u32);
                    }
                }
                self.wet.adjust(delta);
                lend.partial = true;
                #[cfg(feature = "profile")]
                crate::profile::add(crate::profile::Count::ReadCopyMaskWords, written);
            }
            _ => {
                self.wet.copy_from(&live.wet);
                lend.rows.clear();
                lend.columns.clear();
            }
        }
        // The values move; each world keeps its own change journal (`crate::water_journal`):
        // the live world's water has not changed by being lent. This copy's water was
        // replaced wholesale without marking, so its journals start afresh under new
        // identities: a reader keyed to them reads everything once rather than trusting an
        // empty change set (Astra's review: a copy fitted and keyed earlier, then lent another
        // world's water, answered `Some(empty)`).
        self.free.swap_cells(&mut live.free);
        self.soil.swap_buckets(&mut live.soil);
        self.free.reset_journal();
        self.soil.reset_journal();
    }

    /// The other half of [`World::take_readable_from`]: copy the water arrays back from
    /// the read copy `copy`, split by plane across `threads` workers of the water pool
    /// (the `parallel` feature; `1` copies on the caller) — only the cells `lend` says
    /// can differ when it can say so ([`WaterLend`]), else everything.
    pub fn restore_water_from(&mut self, copy: &World, lend: &mut WaterLend, threads: usize) {
        // The restore copies back the values this world held before the lend: no change of
        // its water, so nothing is marked (`Soil::clone_from` keeps this world's journal).
        self.soil.clone_from(&copy.soil);
        if self.free.len() != copy.free.len() {
            self.free.replace(copy.free.to_vec());
            lend.partial = false;
            return;
        }
        let plane = self.config.width as usize * self.config.depth as usize;
        if !lend.partial || plane == 0 {
            crate::world::copy_dense(self.free.cells_unjournaled(), &copy.free, threads);
            return;
        }
        // Free water: the cells wet then or now (the lend's union), and the cells edited in
        // between.
        let words = (self.config.height as usize).div_ceil(crate::world::MASK_ROWS);
        if lend.rows.len() != plane * words {
            crate::world::copy_dense(self.free.cells_unjournaled(), &copy.free, threads);
            return;
        }
        for &i in &lend.edited {
            let (col, y) = (i as usize % plane, i as usize / plane);
            let column = &mut lend.rows[col * words..(col + 1) * words];
            if column.iter().all(|&w| w == 0) {
                lend.columns.push(col as u32);
            }
            column[y / crate::world::MASK_ROWS] |= 1u128 << (y % crate::world::MASK_ROWS);
        }
        // The listed columns by plane: count each plane's cells, place the starts, fill.
        let planes = words * crate::world::MASK_ROWS;
        let starts = &mut lend.starts;
        starts.clear();
        starts.resize(planes + 1, 0);
        let rows = &lend.rows;
        let bits = |c: u32| {
            let c = c as usize;
            rows[c * words..(c + 1) * words].iter().enumerate().flat_map(|(k, &w)| {
                let mut w = w;
                std::iter::from_fn(move || {
                    (w != 0).then(|| {
                        let bit = w.trailing_zeros() as usize;
                        w &= w - 1;
                        k * crate::world::MASK_ROWS + bit
                    })
                })
            })
        };
        for &c in &lend.columns {
            for y in bits(c) {
                starts[y + 1] += 1;
            }
        }
        for y in 0..planes {
            starts[y + 1] += starts[y];
        }
        let cursor = &mut lend.cursor;
        cursor.clear();
        cursor.extend_from_slice(&starts[..planes]);
        let cells = &mut lend.cells;
        cells.clear();
        cells.resize(starts[planes] as usize, 0);
        for &c in &lend.columns {
            for y in bits(c) {
                cells[cursor[y] as usize] = c;
                cursor[y] += 1;
            }
        }
        #[cfg(feature = "profile")]
        {
            use crate::profile::{Count, add};
            add(Count::ReadCopyColumnTests, lend.columns.len() as u64);
            add(Count::ReadCopyCells, cells.len() as u64);
            add(Count::ReadCopyPlanes, starts.windows(2).filter(|w| w[1] > w[0]).count() as u64);
        }
        let (starts, cells) = (&lend.starts, &lend.cells);
        let free = |y: usize, d: &mut [f64], s: &[f64]| {
            for &c in &cells[starts[y] as usize..starts[y + 1] as usize] {
                let c = c as usize;
                d[c] = s[c];
            }
        };
        by_plane(self.free.cells_unjournaled(), &copy.free, plane, threads, free);
    }
}

/// `f(y, dst plane y, src plane y)` for every plane, split across the water pool.
fn by_plane(
    dst: &mut [f64],
    src: &[f64],
    plane: usize,
    threads: usize,
    f: impl Fn(usize, &mut [f64], &[f64]) + Sync,
) {
    #[cfg(feature = "parallel")]
    if threads > 1 {
        use rayon::prelude::*;
        let pool = cubarium_rules::water::host::pool(threads);
        pool.install(|| {
            dst.par_chunks_mut(plane)
                .zip(src.par_chunks(plane))
                .enumerate()
                .for_each(|(y, (d, s))| f(y, d, s));
        });
        return;
    }
    let _ = threads;
    for (y, (d, s)) in dst.chunks_mut(plane).zip(src.chunks(plane)).enumerate() {
        f(y, d, s);
    }
}

crate::heap_struct!(WaterLend {rows, columns, starts, cursor, cells, edited});

/// WATER-COPY's law: lending the water and copying it back by wet column changes nothing.
/// A world lent and restored every tick holds, bit for bit, the water of a twin that is never
/// lent, through water falling across a mask word, cells drying out (the stale buffer holds
/// water the live world no longer has), new wet cells, a dig and a fill the edit record lists,
/// a skipped lend (a chained tick in between) and a read copy replaced by a fresh clone.
#[cfg(test)]
mod tests {
    use crate::{Command, Config, Material, World};

    use super::WaterLend;

    fn free_bits(w: &World) -> Vec<u64> {
        w.view().free.iter().map(|f| f.to_bits()).collect()
    }

    #[test]
    fn a_lent_and_restored_world_holds_the_water_of_one_never_lent() {
        for (height, pour_y) in [(12u32, 10u32), (140, 133)] {
            for threads in [1usize, 4] {
                let at = |t: u32| format!("height {height}, {threads} threads, tick {t}");
                let mut live = World::empty(Config {
                    width: 6,
                    depth: 5,
                    height,
                    voxel_m: 1.0,
                    rain_m_per_s: 0.0,
                    evaporation_m_per_s: 0.02,
                    initial_aquifer_head_m: 0.0,
                    ..Config::default()
                });
                // A floor below the pour, so the water lands, spreads and dries.
                for z in 0..5 {
                    for x in 0..6 {
                        live.apply(Command::SetMaterial { x, y: 1, z, material: Material::Rock });
                    }
                }
                crate::water::begin(&mut live);
                let mut twin = live.clone();
                let mut copy = live.clone();
                let mut lend = WaterLend::default();
                let (mut partial, mut dried, mut wetted) = (0, 0, 0);
                for t in 0..24u32 {
                    let mut both = |c: Command| {
                        live.apply(c.clone());
                        twin.apply(c);
                    };
                    if t % 3 == 0 {
                        both(Command::AddWater {
                            x: i64::from(t % 6),
                            y: pour_y,
                            z: t % 5,
                            volume_m3: 0.6,
                        });
                    }
                    if t == 9 {
                        // A dig and a fill where water stands: listed by the edit record.
                        both(Command::SetMaterial { x: 2, y: 1, z: 2, material: Material::Air });
                        both(Command::SetMaterial { x: 3, y: 2, z: 2, material: Material::Rock });
                    }
                    if t == 14 {
                        // A lend skipped: a chained tick in between.
                        live.step_with(threads);
                        twin.step_with(threads);
                        crate::water::begin(&mut live);
                    }
                    if t == 18 {
                        // The read copy replaced by a fresh clone, the lend kept.
                        copy = live.clone();
                    }
                    let before = free_bits(&copy);
                    copy.take_readable_from(&mut live, &mut lend);
                    partial += usize::from(lend.partial);
                    live.restore_water_from(&copy, &mut lend, threads);
                    let now = free_bits(&live);
                    dried += before.iter().zip(&now).filter(|(b, n)| **b != 0 && **n == 0).count();
                    wetted += before.iter().zip(&now).filter(|(b, n)| **b == 0 && **n != 0).count();
                    assert_eq!(now, free_bits(&twin), "{}: the restored water is the twin's", at(t));
                    assert_eq!(free_bits(&copy), now, "{}: the read copy holds the lent water", at(t));
                    let mut wet = Vec::new();
                    assert!(copy.view().wet_cells(&mut wet), "{}: the copy's wet set is trusted", at(t));
                    wet.sort_unstable();
                    let truth: Vec<usize> =
                        now.iter().enumerate().filter_map(|(i, &f)| (f != 0).then_some(i)).collect();
                    assert_eq!(wet, truth, "{}: the copy's wet set is the water it was lent", at(t));
                    live.step_with(threads);
                    twin.step_with(threads);
                    crate::water::begin(&mut live);
                }
                // The fixture exercises what it claims: the by-column path ran, and the
                // stale buffer held cells that dried and missed cells that wetted.
                assert!(partial >= 15, "height {height}: partial restores {partial}");
                assert!(dried > 0 && wetted > 0, "height {height}: dried {dried}, wetted {wetted}");
            }
        }
    }
}

#[cfg(test)]
#[path = "lend_indep_tests.rs"]
mod indep_tests;
