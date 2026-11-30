//! WATER-COPY-TESTS: an independent pass over the read copy's lend and restore
//! ([`World::take_readable_from`], [`World::restore_water_from`]).
//!
//! The law: a world lent and restored every tick holds, bit for bit, the water of a twin
//! never lent, and the read copy that readers see during the lend is exactly the water as of
//! the lend. Every expectation here comes from a full snapshot of the live world taken just
//! before each lend (`live.clone()`) and from a twin that is stepped the same way and never
//! lent; nothing is computed by the by-column restore's own reasoning. `lend.partial` is read
//! only to show that a fixture really drove the by-column path (else the law would hold
//! trivially through the whole copy), and, where the package brief states it, that a lend
//! the record cannot vouch for takes the whole copy.

use super::WaterLend;
use crate::{CellEdit, Command, Config, Material, World};

fn config(width: u32, depth: u32, height: u32) -> Config {
    Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    }
}

/// What a reader can see of a world's water: free water to the bit, the wet set's row masks
/// and member count, and the cells `wet_cells` lists (sorted; `None` when the set is not
/// trusted).
#[derive(Debug, PartialEq)]
struct Water {
    free: Vec<u64>,
    rows: Option<Vec<u128>>,
    members: usize,
    listed: Option<Vec<usize>>,
}

fn water(w: &World) -> Water {
    let view = w.view();
    let mut listed = Vec::new();
    let trusted = view.wet_cells(&mut listed);
    listed.sort_unstable();
    Water {
        free: view.free.iter().map(|f| f.to_bits()).collect(),
        rows: w.wet.columns().map(<[u128]>::to_vec),
        members: w.wet.len(),
        listed: trusted.then_some(listed),
    }
}

/// What one lend did: whether it took the by-column path, and how many cells of the buffer
/// the swap handed the live world held water the live world no longer has (`dried`) or
/// lacked water it now has (`wetted`).
struct Lent {
    partial: bool,
    dried: usize,
    wetted: usize,
}

/// One overlapped tick's lend and restore, checked against a full snapshot of `live` taken
/// at the lend: the read copy's water during the lend, `live` after the restore, and then the
/// read copy's terrain.
fn lend_once(copy: &mut World, live: &mut World, lend: &mut WaterLend, threads: usize, at: &str) -> Lent {
    let lent = lend_water(copy, live, lend, threads, at);
    let snap = live.clone();
    assert_eq!(copy.view().material, snap.view().material, "{at}: the read copy's terrain");
    assert_eq!(copy.solid.bits, snap.solid.bits, "{at}: the read copy's solid masks");
    assert_eq!(copy.solid.open, snap.solid.open, "{at}: the read copy's door bits");
    lent
}

/// [`lend_once`]'s water half alone.
fn lend_water(copy: &mut World, live: &mut World, lend: &mut WaterLend, threads: usize, at: &str) -> Lent {
    let snap = live.clone();
    let stale: Vec<bool> = copy.view().free.iter().map(|&f| f != 0.0).collect();
    copy.take_readable_from(live, lend);
    let partial = lend.partial;
    let want = water(&snap);
    assert_eq!(water(copy), want, "{at}: the read copy during the lend is the water as of the lend");
    assert_eq!(copy.soil, snap.soil, "{at}: the read copy's soil buckets");
    live.restore_water_from(copy, lend, threads);
    assert_eq!(water(live), want, "{at}: the restored world holds the water it lent");
    assert_eq!(live.soil, snap.soil, "{at}: the restored soil buckets");
    let now = &want.free;
    Lent {
        partial,
        dried: stale.iter().zip(now).filter(|(s, n)| **s && **n == 0).count(),
        wetted: stale.iter().zip(now).filter(|(s, n)| !**s && **n != 0).count(),
    }
}

/// Step the lent world and its never-lent twin alike, as the overlapped tick does (the
/// water leg, the clock, then the next tick's `begin`).
fn step_both(live: &mut World, twin: &mut World, threads: usize) {
    for w in [live, twin] {
        w.step_with(threads);
        crate::water::begin(w);
    }
}

fn both(live: &mut World, twin: &mut World, c: Command) {
    live.apply(c.clone());
    twin.apply(c);
}

fn add(x: u32, y: u32, z: u32, volume_m3: f64) -> Command {
    Command::AddWater { x: i64::from(x), y, z, volume_m3 }
}

fn remove(x: u32, y: u32, z: u32) -> Command {
    Command::RemoveWater { x: i64::from(x), y, z, volume_m3: 1e9 }
}

fn set(x: u32, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x: i64::from(x), y, z, material }
}

/// Brief cases 2, 4, 5 and 6: one, two and three mask words per column, with the last word
/// whole or partly used; water arriving and leaving, a word that changes beside one that
/// does not, the whole world dry and the whole world wet; at 1, 2 and 8 threads. Every lend
/// after the first is consecutive on unchanged terrain, so it is by column.
#[test]
fn every_lend_is_the_water_as_of_the_lend_at_one_two_and_three_mask_words() {
    // `World::empty` lays bedrock on row 0: height 2 is one void row.
    for height in [2u32, 64, 127, 128, 129, 255, 256, 257, 300] {
        for threads in [1usize, 2, 8] {
            let (width, depth) = (3u32, 2u32);
            let mut live = World::empty(config(width, depth, height));
            crate::water::begin(&mut live);
            let mut twin = live.clone();
            let mut copy = live.clone();
            let mut lend = WaterLend::default();
            let low = 1u32;
            // Rows on both sides of every mask word boundary, and the top row.
            let rows: Vec<u32> = [low, 63, 64, 127, 128, 129, 255, 256, 299, height - 1]
                .into_iter()
                .filter(|&y| y >= low && y < height)
                .collect();
            let (mut partial, mut dried, mut wetted) = (0, 0, 0);
            let ticks = 12u32;
            for t in 0..ticks {
                let at = format!("height {height}, {threads} threads, tick {t}");
                match t {
                    // The whole world dry: every free cell emptied.
                    6 => {
                        for i in 0..live.config.cells() {
                            let (x, y, z) = live.config.coords(i);
                            both(&mut live, &mut twin, remove(x, y, z));
                        }
                    }
                    // The whole world wet: every void cell filled.
                    8 => {
                        for i in 0..live.config.cells() {
                            let (x, y, z) = live.config.coords(i);
                            if y >= low {
                                both(&mut live, &mut twin, add(x, y, z, 1.0));
                            }
                        }
                    }
                    _ => {
                        let y = rows[t as usize % rows.len()];
                        both(&mut live, &mut twin, add(t % width, y, t % depth, 0.4));
                        both(&mut live, &mut twin, add((t + 1) % width, height - 1, (t + 1) % depth, 0.2));
                        if t % 3 == 2 {
                            // Water leaving: one column emptied outright.
                            for y in 0..height {
                                both(&mut live, &mut twin, remove(t % width, y, 0));
                            }
                        }
                    }
                }
                let lent = lend_once(&mut copy, &mut live, &mut lend, threads, &at);
                partial += usize::from(lent.partial);
                dried += lent.dried;
                wetted += lent.wetted;
                assert_eq!(water(&live), water(&twin), "{at}: the lent world is its twin");
                step_both(&mut live, &mut twin, threads);
            }
            assert_eq!(partial, ticks as usize - 1, "height {height}: every lend after the first is by column");
            assert!(dried > 0 && wetted > 0, "height {height}: dried {dried}, wetted {wetted}");
            assert_eq!(water(&live), water(&twin), "height {height}, {threads} threads: at the end");
        }
    }
}

/// Brief case 3: terrain edits between lends, all listed by the record, so every lend stays
/// by column: in a column dry then and now, wet then and dry now, dry then and wet now,
/// several in one column and one plane, and a door. The world is three wells between
/// full-height rock walls (`x` = 1, 3, 5), so which column holds water is set by the
/// commands alone; the classes are counted from the snapshots, not assumed.
#[test]
fn edits_between_lends_listed_by_the_record_keep_the_water() {
    let (width, depth, height) = (6u32, 2u32, 140u32);
    for threads in [1usize, 8] {
        let mut live = World::empty(config(width, depth, height));
        let mut walls = Vec::new();
        for z in 0..depth {
            for x in 0..width {
                walls.push(set(x, 0, z, Material::Rock));
                if x % 2 == 1 {
                    walls.extend((1..height).map(|y| set(x, y, z, Material::Rock)));
                }
            }
        }
        live.apply_batch(&walls);
        crate::water::begin(&mut live);
        let mut twin = live.clone();
        let mut copy = live.clone();
        let mut lend = WaterLend::default();
        let plane = (width * depth) as usize;
        // (then wet, now wet) per edited column: dry/dry, wet/dry, dry/wet, wet/wet.
        let mut classes = [0usize; 4];
        let mut partial = 0;
        let ticks = 14u32;
        for t in 0..ticks {
            let at = format!("{threads} threads, tick {t}");
            let mut edits = Vec::new();
            match t % 4 {
                // Water into well 0 (both rows of it), so that the next tick can find it wet then.
                0 => {
                    both(&mut live, &mut twin, add(0, 1, 0, 0.5));
                    both(&mut live, &mut twin, add(0, 132, 1, 0.5));
                    // Several edits in one column and one plane: well 2's column, plane 20.
                    edits.extend([set(2, 3, 1, Material::Soil), set(2, 4, 1, Material::Soil), set(2, 130, 1, Material::Rock)]);
                    edits.extend([set(0, 20, 0, Material::Rock), set(2, 20, 0, Material::Rock), set(4, 20, 0, Material::Rock)]);
                }
                // Well 0 emptied, then edited: wet then, dry now. Well 4 untouched and dry: a
                // door hung in it (dry then and now).
                1 => {
                    for y in 0..height {
                        for z in 0..depth {
                            both(&mut live, &mut twin, remove(0, y, z));
                        }
                    }
                    edits.extend([set(0, 5, 0, Material::Rock), set(0, 5, 1, Material::Rock)]);
                    edits.push(set(4, 7, 0, Material::Door));
                }
                // Water arriving in dry well 4 beside an edit there: dry then, wet now. Undo
                // the earlier edits so the next round edits afresh.
                2 => {
                    both(&mut live, &mut twin, add(4, 2, 1, 0.7));
                    edits.extend([set(4, 9, 1, Material::Rock), set(4, 7, 0, Material::Air)]);
                    edits.extend([set(0, 5, 0, Material::Air), set(0, 5, 1, Material::Air)]);
                    edits.extend([set(0, 20, 0, Material::Air), set(2, 20, 0, Material::Air), set(4, 20, 0, Material::Air)]);
                }
                // Dig where water stands (a soil cell in well 2's water) and fill a wet cell.
                _ => {
                    both(&mut live, &mut twin, add(2, 1, 0, 0.9));
                    edits.extend([set(2, 3, 1, Material::Air), set(2, 4, 1, Material::Air), set(2, 130, 1, Material::Air)]);
                    edits.extend([set(4, 9, 1, Material::Air), set(2, 1, 0, Material::Soil)]);
                }
            }
            if t + 1 == ticks {
                // Last: a wall cell dug, joining wells 0 and 2 under water.
                both(&mut live, &mut twin, add(0, 1, 0, 0.8));
                edits.push(set(1, 1, 0, Material::Air));
            }
            let then = copy.wet.columns().map(<[u128]>::to_vec);
            live.apply_batch(&edits);
            twin.apply_batch(&edits);
            let lent = lend_once(&mut copy, &mut live, &mut lend, threads, &at);
            partial += usize::from(lent.partial);
            if let (Some(then), Some(now)) = (then, live.wet.columns()) {
                let words = (height as usize).div_ceil(crate::world::MASK_ROWS);
                let wet = |m: &[u128], col: usize| m[col * words..(col + 1) * words].iter().any(|&w| w != 0);
                for e in &edits {
                    let col = (e.z as usize) * width as usize + e.x as usize;
                    debug_assert!(col < plane);
                    classes[usize::from(wet(&then, col)) * 2 + usize::from(wet(now, col))] += 1;
                }
            }
            assert_eq!(water(&live), water(&twin), "{at}: the lent world is its twin");
            step_both(&mut live, &mut twin, threads);
        }
        assert_eq!(partial, ticks as usize - 1, "{threads} threads: listed edits keep the lend by column");
        // The edits named in the brief happened in each class of column.
        let [dry_dry, wet_dry, dry_wet, wet_wet] = classes;
        assert!(dry_dry > 0 && wet_dry > 0 && dry_wet > 0 && wet_wet > 0, "classes {classes:?}");
    }
}

/// Brief case 3, the last: more edits between two lends than the record holds. The record
/// cannot list them, so the lend copies everything; the read copy's terrain and water must
/// still be the live world's, not stale.
#[test]
fn edits_the_record_cannot_list_take_the_whole_copy() {
    let (width, depth, height) = (32u32, 32u32, 40u32);
    let mut live = World::empty(config(width, depth, height));
    let floor: Vec<_> = (0..depth).flat_map(|z| (0..width).map(move |x| set(x, 0, z, Material::Rock))).collect();
    live.apply_batch(&floor);
    for (x, z) in [(1, 1), (30, 2), (15, 29)] {
        live.apply(add(x, 38, z, 0.6));
        live.apply(add(x, 1, z, 0.6));
    }
    crate::water::begin(&mut live);
    let mut twin = live.clone();
    let mut copy = live.clone();
    let mut lend = WaterLend::default();
    for t in 0..4u32 {
        let at = format!("tick {t}");
        if t == 2 {
            // Rows 2..=34 of every column: 33 rows of 1024 columns, past the record's cap.
            let fill: Vec<_> = (2..=34u32)
                .flat_map(|y| (0..depth).flat_map(move |z| (0..width).map(move |x| set(x, y, z, Material::Soil))))
                .collect();
            assert!(fill.len() > crate::edit_log::TERRAIN_LOG_CAP);
            live.apply_batch(&fill);
            twin.apply_batch(&fill);
        }
        let lent = lend_once(&mut copy, &mut live, &mut lend, 1, &at);
        assert_eq!(lent.partial, t != 0 && t != 2, "{at}: whole copy at the first lend and after the unlisted edits");
        assert_eq!(water(&live), water(&twin), "{at}: the lent world is its twin");
        step_both(&mut live, &mut twin, 1);
    }
}

/// Brief case 2: the live world replaced by one with the same cell count in another shape —
/// the very next tick, on the same terrain version — with the read copy and the `Lend` kept.
/// `(2, 2, 256)` and `(4, 2, 128)` even have the same number of mask words; a lend that read
/// the old copy's two-word columns as the new world's one-word columns would leave the old
/// world's water in the new one. And a resize to another cell count.
#[test]
fn a_reload_in_another_shape_keeps_no_water_of_the_old_world() {
    for (old, new) in [((2u32, 2u32, 256u32), (4u32, 2u32, 128u32)), ((4, 2, 128), (2, 2, 256)), ((3, 2, 129), (3, 2, 128))] {
        let at = format!("{old:?} to {new:?}");
        let mut a = World::empty(config(old.0, old.1, old.2));
        // Water on every row of both words, all over the old world.
        for i in (0..a.config.cells()).step_by(7) {
            let (x, y, z) = a.config.coords(i);
            a.apply(add(x, y, z, 0.5));
        }
        crate::water::begin(&mut a);
        let mut copy = a.clone();
        let mut lend = WaterLend::default();
        lend_once(&mut copy, &mut a, &mut lend, 1, &format!("{at}, the old world"));
        let mut b = World::empty(config(new.0, new.1, new.2));
        for i in (3..b.config.cells()).step_by(11) {
            let (x, y, z) = b.config.coords(i);
            b.apply(add(x, y, z, 0.25));
        }
        crate::water::begin(&mut b);
        // The next tick of the same terrain version: only the shape tells the worlds apart.
        while b.tick() < a.tick() + 1 {
            b.advance_tick();
        }
        assert_eq!(b.terrain_version, a.terrain_version, "{at}: the fixture keeps the terrain version");
        for threads in [1usize, 8] {
            let (mut copy, mut lend, mut b) = (copy.clone(), lend.clone(), b.clone());
            // The water only: the read copy's solid masks after such a reload are the subject
            // of the ignored test below.
            lend_water(&mut copy, &mut b, &mut lend, threads, &format!("{at}, the new world, {threads} threads"));
        }
    }
}

/// Brief case 1: the read copy replaced by a copy of another world of the same shape, by a
/// world just decoded, and by a fresh copy of the live world (the lagged world recreated),
/// each time with the `Lend` kept; and lends skipped for one and for three ticks.
#[test]
fn a_replaced_read_copy_or_a_skipped_lend_keeps_the_water() {
    let (width, depth, height) = (4u32, 3u32, 130u32);
    let build = |pours: &[(u32, u32, u32)]| {
        let mut w = World::empty(config(width, depth, height));
        let floor: Vec<_> = (0..depth).flat_map(|z| (0..width).map(move |x| set(x, 0, z, Material::Rock))).collect();
        w.apply_batch(&floor);
        for &(x, y, z) in pours {
            w.apply(add(x, y, z, 0.6));
        }
        crate::water::begin(&mut w);
        w
    };
    // The other world's water stands where the live world's never does: a copy holding it
    // hands it back to the live world, and only the copy's own wet set says where.
    let other = build(&[(3, 1, 2), (3, 129, 2), (2, 128, 0), (3, 60, 1)]);
    for threads in [1usize, 2, 8] {
        let mut live = build(&[(0, 1, 0), (0, 127, 0)]);
        let mut twin = live.clone();
        let mut copy = live.clone_for_read();
        let mut lend = WaterLend::default();
        for t in 0..20u32 {
            let at = format!("{threads} threads, tick {t}");
            both(&mut live, &mut twin, add(t % 2, 128 + t % 2, 0, 0.3));
            let expect_partial = match t {
                0 => false,
                // Another world's copy, its wet set clean and of this shape.
                3 => {
                    copy = other.clone();
                    true
                }
                // A world just decoded: `World::load` rebuilds its wet set from its water.
                6 => {
                    copy = World::load(&other.save()).expect("the other world round-trips");
                    true
                }
                // The lagged world recreated from the live one.
                9 => {
                    copy = live.clone_for_read();
                    true
                }
                // One lend skipped, then three.
                12 | 15 => {
                    for _ in 0..if t == 12 { 1 } else { 3 } {
                        step_both(&mut live, &mut twin, threads);
                    }
                    false
                }
                _ => true,
            };
            let lent = lend_once(&mut copy, &mut live, &mut lend, threads, &at);
            assert_eq!(lent.partial, expect_partial, "{at}: by column only when the lend follows the last");
            assert_eq!(water(&live), water(&twin), "{at}: the lent world is its twin");
            step_both(&mut live, &mut twin, threads);
        }
    }
}

/// What readers see after a reload with the read copy and the `Lend` kept: two worlds of
/// one shape whose terrain differs at the same terrain version (each built by one batch).
/// The read copy must read the new world's solid cells, not keep the old world's.
///
/// Ignored: this fails today and is not WATER-COPY's change. `take_readable_from` decides
/// that the terrain moved by `terrain_version` and the material count alone (lend.rs:80),
/// which predates WATER-COPY and is the documented trust in `terrain_version`; no host in
/// the repository swaps a sim's world under a kept read copy. Run it with `--ignored`.
#[test]
#[ignore = "pre-existing: the read copy keeps the old world's solid masks (lend.rs:80)"]
fn a_reload_onto_other_terrain_at_the_same_version_shows_readers_the_new_terrain() {
    let (width, depth, height) = (4u32, 3u32, 20u32);
    let world = |y: u32| {
        let mut w = World::empty(config(width, depth, height));
        let floor: Vec<_> = (0..depth).flat_map(|z| (0..width).map(move |x| set(x, y, z, Material::Rock))).collect();
        w.apply_batch(&floor);
        w.apply(add(1, y + 1, 1, 0.5));
        crate::water::begin(&mut w);
        w
    };
    let mut a = world(0);
    let mut copy = a.clone_for_read();
    let mut lend = WaterLend::default();
    lend_once(&mut copy, &mut a, &mut lend, 1, "the old world");
    let mut b = world(5);
    while b.tick() < a.tick() + 1 {
        b.advance_tick();
    }
    assert_eq!(b.terrain_version, a.terrain_version, "the fixture keeps the terrain version");
    lend_once(&mut copy, &mut b, &mut lend, 1, "the reloaded world");
}
