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
#[derive(Clone, Debug, Default)]
pub struct WaterLend {
    /// The live world's wet row masks at the last lend (the cells its stale buffer can
    /// hold free water in) and at this one.
    wet_then: Vec<u128>,
    wet_now: Vec<u128>,
    /// Union of active rows per word, reused by tall-world lends.
    any: Vec<u128>,
    /// Their union for the restore, kept warm instead of allocated every tick.
    rows: Vec<u128>,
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
        // The wet set describes the free water swapped in below, so it travels with it: a
        // view of this copy answers `wet_cells` for the water it holds, not the water of
        // the tick it was cloned on.
        self.wet.copy_from(&live.wet);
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

        // The lend: partial only one tick after the last, on unchanged terrain or terrain
        // whose edits the record listed (their cells join the restore), with row masks this
        // tick and last.
        let key = (live.tick, live.terrain_version);
        let follows = lend.last.is_some_and(|(t, v)| t + 1 == key.0 && (v == key.1 || local));
        std::mem::swap(&mut lend.wet_then, &mut lend.wet_now);
        lend.wet_now.clear();
        match live.wet.columns() {
            Some(cols) if !live.wet.needs_rebuild(live.config.cells()) => {
                lend.wet_now.extend_from_slice(cols);
                #[cfg(feature = "profile")]
                crate::profile::add(crate::profile::Count::ReadCopyMaskWords, 2 * cols.len() as u64);
                lend.partial = follows && lend.wet_then.len() == cols.len();
            }
            _ => lend.partial = false,
        }
        lend.last = Some(key);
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
        // Free water: the cells wet then or now, and the cells edited in between.
        lend.rows.clear();
        lend.rows
            .extend(lend.wet_then.iter().zip(&lend.wet_now).map(|(a, b)| a | b));
        let words = self.config.height as usize;
        let words = words.div_ceil(crate::world::MASK_ROWS);
        for &i in &lend.edited {
            let (col, y) = (i as usize % plane, i as usize / plane);
            lend.rows[col * words + y / crate::world::MASK_ROWS] |= 1u128 << (y % crate::world::MASK_ROWS);
        }
        let rows = &lend.rows;
        let any_word = if words == 1 {
            rows.iter().fold(0u128, |a, r| a | r)
        } else {
            0
        };
        // Short worlds keep the allocation-free one-word path.
        let any = &mut lend.any;
        any.clear();
        if words > 1 {
            any.resize(words, 0u128);
            for column in rows.chunks_exact(words) {
                for (a, &word) in any.iter_mut().zip(column) {
                    *a |= word;
                }
            }
        }
        let free = |y: usize, d: &mut [f64], s: &[f64]| {
            let k = y / crate::world::MASK_ROWS;
            let bit = y % crate::world::MASK_ROWS;
            let word = if words == 1 { any_word } else { any[k] };
            if (word >> bit) & 1 == 0 {
                return;
            }
            #[cfg(feature = "profile")]
            let mut copied = 0u64;
            for (c, r) in rows.chunks_exact(words).enumerate() {
                if (r[k] >> bit) & 1 != 0 {
                    d[c] = s[c];
                    #[cfg(feature = "profile")]
                    {
                        copied += 1;
                    }
                }
            }
            #[cfg(feature = "profile")]
            {
                use crate::profile::{Count, add};
                add(Count::ReadCopyPlanes, 1);
                add(Count::ReadCopyColumnTests, d.len() as u64);
                add(Count::ReadCopyCells, copied);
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

crate::heap_struct!(WaterLend {wet_then, wet_now, any, rows, edited});
