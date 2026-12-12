//! Presenter-side reservations and reverse brick membership. Capacity includes cells
//! thinned or clipped by the shader. The GPU alone decides which fade orphans still show.
use super::*;
use std::collections::BTreeSet;
use std::sync::Arc;

type Footprint = BTreeMap<u32, u32>;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Range {
    pub start: u32,
    pub capacity: u32,
}

impl Range {
    fn reserve(&mut self, heap: &mut Spans, n: u32) {
        if n == self.capacity {
            return;
        }
        if n != 0 && n < self.capacity {
            heap.release(self.start + n, self.capacity - n);
            self.capacity = n;
            return;
        }
        if self.capacity != 0 {
            heap.release(self.start, self.capacity);
        }
        self.start = if n == 0 { 0 } else { heap.alloc(n) };
        self.capacity = n;
    }
}

/// A stand's halo is read as a whole on every shadow publication. Keep the
/// sorted bricks together once built. Five fit beside the length and tag in
/// the space of the old set header on a 64-bit host.
#[derive(Clone)]
enum Halo {
    Inline([u32; 5], u8),
    Large(Box<[u32]>),
}

impl Default for Halo {
    fn default() -> Self { Self::Inline([0; 5], 0) }
}

impl Halo {
    fn from_set(bricks: BTreeSet<u32>) -> Self {
        let mut ids = [0; 5];
        let len = bricks.len();
        if len > ids.len() {
            return Self::Large(bricks.into_iter().collect());
        }
        for (to, id) in ids.iter_mut().zip(bricks) { *to = id; }
        Self::Inline(ids, len as u8)
    }

    fn bricks(&self) -> &[u32] {
        match self {
            Self::Inline(ids, len) => &ids[..*len as usize],
            Self::Large(ids) => ids,
        }
    }
}

#[derive(Clone, Default)]
struct Stand {
    range: Range,
    footprint: Footprint,
    halo: Halo,
    orphan_pages: Footprint,
    orphan_halo: BTreeSet<u32>,
    row_keys: BTreeSet<u32>,
    orphan_keys: BTreeSet<u32>,
}

#[derive(Clone, Default)]
pub(super) struct Page {
    pub range: Range,
    pub stands: BTreeSet<u32>,
    bound: u32,
}

#[derive(Clone, Default)]
///
/// APP-STALL: every stand and page sits behind its own `Arc`, so cloning the whole (a dense
/// revision's back copy, `plant_revision.rs`'s `freeze`) and dropping the copy it replaces
/// cost one count per entry, not a copy of every set; a write copies only the entry it
/// changes, and only while the other copy still shares it (`Arc::make_mut`). The row users
/// are not shared: a few rows hold most stands (each changed stand would copy them), and only
/// a copy that expands reads them, so the frozen copy hands them to its back copy whole
/// ([`Self::hand_rows_to`]).
pub(super) struct PlantRanges {
    /// APP-STALL-2: dense by slot in shared chunks (`plant_cow.rs`): a back copy shares the
    /// table itself, not only its entries.
    stands: super::cow::CowSlots<Arc<Stand>>,
    pub pages: BTreeMap<u32, Arc<Page>>,
    pub cells: Spans,
    pub bins: Spans,
    users_of_row: HashMap<u32, BTreeSet<u32>>,
    /// Number of 64-cell workgroups per reserved brick. Zero for absent pages. The
    /// emitter halos and dirty columns need only this, not the page's stands.
    page_groups: super::cow::CowVec<u32>,
    /// Changes only when a page gains or loses a workgroup (including removal).
    page_epoch: u64,
}

impl ShapeLib {
    fn add_footprint(&self, r: &GpuInstance, id: u32, fill: &[u32; 4],
        dims: (u32, u32, u32), wrap: bool, pages: &mut Footprint, halo: &mut BTreeSet<u32>) {
        let (w, h, d) = dims;
        let (bw, bh, _) = crate::voxel::brick_dims(w, h, d);
        // APP-STALL-2: a model's cells run through few bricks. A run of cells in one brick is
        // counted in one entry update, and a cell whose neighbours all lie in its own brick
        // adds that brick to the halo once per run (the sets come out the same).
        let mut run: Option<(u32, u32)> = None;
        let mut last_halo = None;
        for c in self.model(id) {
            let [dx, dy, dz] = unpack(c[0]);
            let tag = c[1] & 255;
            let layer = (tag & 15) as usize;
            if matches!(tag >> 4, 1 | 2) && layer < 4 && fill[layer] < FULL
                && threshold(r.stand_id(), [dx, dy, dz], layer) >= fill[layer] {
                continue;
            }
            let (x, z) = match r.bits & 3 {
                0 => (dx, dz),
                1 => (dz, -dx),
                2 => (-dx, -dz),
                _ => (-dz, dx),
            };
            let y = ((r.anchor >> 12) & 1023) as i32 + dy;
            let z = (r.anchor >> 22) as i32 + z;
            if !(0..h as i32).contains(&y) || (!wrap && !(0..d as i32).contains(&z)) {
                continue;
            }
            let x = ((r.anchor & 4095) as i32 + x).rem_euclid(w as i32);
            let z = z.rem_euclid(d as i32);
            let brick = crate::voxel::brick_of(w, h, x as u32, y as u32, z as u32);
            match &mut run {
                Some((b, n)) if *b == brick => *n += 1,
                _ => {
                    if let Some((b, n)) = run.replace((brick, 1)) { *pages.entry(b).or_default() += n; }
                }
            }
            let inside = |v: i32, size: u32| v as u32 % BRICK != 0 && v as u32 % BRICK != BRICK - 1 && (v + 1) < size as i32;
            if inside(x, w) && inside(y, h) && inside(z, d) {
                let own = x as u32 / BRICK + bw * (y as u32 / BRICK + bh * (z as u32 / BRICK));
                if last_halo != Some(own) {
                    halo.insert(own);
                    last_halo = Some(own);
                }
                continue;
            }
            last_halo = None;
            // Deduplicate each axis before crossing them. Even a partial last brick
            // wraps at the edge of the world, rather than at the edge of its padding.
            let axis = |v: i32, size: u32, wraps: bool| {
                let mut bricks = [u32::MAX; 3];
                let mut count = 0;
                for at in v-1..=v+1 {
                    let at = if wraps { at.rem_euclid(size as i32) } else { at.clamp(0, size as i32-1) };
                    let b = at as u32 / BRICK;
                    if !bricks[..count].contains(&b) {
                        bricks[count] = b;
                        count += 1;
                    }
                }
                bricks
            };
            let xs = axis(x, w, true);
            let ys = axis(y, h, false);
            let zs = axis(z, d, wrap);
            for bz in zs.into_iter().take_while(|&b| b != u32::MAX) {
                for by in ys.into_iter().take_while(|&b| b != u32::MAX) {
                    for bx in xs.into_iter().take_while(|&b| b != u32::MAX) {
                        halo.insert(bx + bw * (by + bh * bz));
                    }
                }
            }
        }
        if let Some((b, n)) = run { *pages.entry(b).or_default() += n; }
    }

    // The complete per-side input to row_keys. Position, orientation and fill
    // can move or thin cells, but cannot add any colour row to the model.
    fn row_side(r: &GpuInstance, previous: bool) -> (u32, u8, u32) {
        if previous { (r.prev_shape, (r.look >> 8) as u8, r.prev_accent) }
        else { (r.shape, r.look as u8, r.accent) }
    }

    /// Possible table references for this shape/appearance, including previous
    /// rows during fades. Fill and clipping can only remove references.
    fn row_keys(&self, r: &GpuInstance, previous: bool, keys: &mut BTreeSet<u32>) {
        let (id, look, accent) = Self::row_side(r, previous);
        let look = u32::from(look);
        let Some(&head) = self.heads.get(id as usize) else { return };
        let layout = self.keys;
        let bands = layout.bands.max(1);
        let levels = layout.wilt_levels.max(1);
        let materials = layout.materials.max(1);
        let band_of = |y: i32, top: i32| {
            if top <= 0 { return bands - 1; }
            (2 * y.clamp(0, top) as u32 * (bands - 1) + top as u32) / (2 * top as u32)
        };
        let species = (r.bits >> SPECIES_SHIFT) & 255;
        let cured = (look >> 6) & 1;
        let wilt = if cured != 0 { 0 } else { look & 15 };
        for c in self.model(id) {
            let off = unpack(c[0]);
            let kind = (c[1] >> 4) & 15;
            let material = (c[1] >> 8) & 255;
            let band = band_of(off[1], head[2] as i32);
            let (class, band, tint, ripe) = match kind {
                0 => (0, band, 0, 1),
                1 | 2 => (kind, band, wilt, 1),
                3 => (3, band, 0, u32::from(material != u32::from(layout.warm)
                    || threshold(r.stand_id(), off, 255) < accent)),
                4 => (1, bands - 1, wilt, 1),
                _ => {
                    let base = head[3] as i16 as i32;
                    let top = (head[3] >> 16) as i16 as i32;
                    (4, band_of(off[1] - base, top - base), 0, (look >> 7) & 1)
                }
            };
            let lip = if class == 1 && material == u32::from(layout.lip_material) { (look >> 4) & 3 } else { 0 };
            let cured_key = if matches!(kind, 0 | 3 | 5) { 0 } else { cured };
            let index = ((species * 5 + class) * materials + material.min(materials - 1)) * bands + band;
            let index = (index * levels + tint.min(levels - 1)) * 4 + 2 * u32::from(kind == 3) + ripe;
            keys.insert((index * 3 + lip) * 2 + cured_key);
        }
    }

    // Only a crossing of a cell's 24-bit thinning threshold changes the effective fill.
    pub(super) fn same_fill(&self, id: u32, stand: u64, a: &[u32;4], b: &[u32;4]) -> bool {
        a == b || self.model(id).iter().all(|c| {
            let tag = c[1] & 255;
            let layer = (tag & 15) as usize;
            if !matches!(tag >> 4, 1 | 2) || layer >= 4 || a[layer] == b[layer] {
                return true;
            }
            let threshold = threshold(stand, unpack(c[0]), layer);
            (threshold < a[layer]) == (threshold < b[layer])
        })
    }
}

fn unpack(w: u32) -> [i32;3] {
    [(w << 22) as i32 >> 22, (w << 10) as i32 >> 20, w as i32 >> 22]
}

fn threshold(stand: u64, [x, y, z]: [i32; 3], layer: usize) -> u32 {
    let key = (x as u16 as u64) | ((y as u16 as u64) << 16)
        | ((z as u16 as u64) << 32) | ((layer as u64) << 48);
    (mix(mix(stand) ^ key) >> 40) as u32
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

impl PlantRanges {
    /// APP-STALL: the row users, moved to `to` (this copy keeps none). For a frozen front
    /// whose back copy `to` takes over every row change (`plant_revision.rs`'s `freeze`).
    pub(super) fn hand_rows_to(&mut self, to: &mut PlantRanges) {
        to.users_of_row = std::mem::take(&mut self.users_of_row);
    }

    pub fn touch_row(&self, key: u32, pages: &mut BTreeSet<u32>) {
        if let Some(slots) = self.users_of_row.get(&key) {
            for &slot in slots { self.touch(slot, pages); }
        }
    }

    pub(super) fn same_row_inputs(old: &GpuInstance, new: &GpuInstance) -> bool {
        let inputs = |r: &GpuInstance| (
            r.id, (r.bits >> SPECIES_SHIFT) & 255,
            (r.bits & BIT_LEAVING == 0).then(|| ShapeLib::row_side(r, false)),
            (!settled(r)).then(|| ShapeLib::row_side(r, true)),
        );
        old.alive() && new.alive() && inputs(old) == inputs(new)
    }

    pub fn refresh_rows(&mut self, lib: &ShapeLib, r: &GpuInstance, capture: bool, captured: bool) {
        let Some(stand) = self.stands.get_mut(&r.slot) else { return };
        let stand = Arc::make_mut(stand);
        let old = std::mem::take(&mut stand.row_keys);
        if !captured { stand.orphan_keys.clear(); }
        if captured && capture { stand.orphan_keys.extend(&old); }
        stand.row_keys.clone_from(&stand.orphan_keys);
        if r.bits & BIT_LEAVING == 0 { lib.row_keys(r, false, &mut stand.row_keys); }
        if !settled(r) && (r.bits & BIT_LEAVING != 0 || ShapeLib::row_side(r, true) != ShapeLib::row_side(r, false)) {
            lib.row_keys(r, true, &mut stand.row_keys);
        }
        for key in old.difference(&stand.row_keys) {
            if let Some(users) = self.users_of_row.get_mut(key) {
                users.remove(&r.slot);
                if users.is_empty() { self.users_of_row.remove(key); }
            }
        }
        for &key in stand.row_keys.difference(&old) {
            self.users_of_row.entry(key).or_default().insert(r.slot);
        }
    }

    /// Physical addresses may fragment while total live capacity still fits.
    /// All current stands are rewritten together on the exceptional compaction.
    pub fn compact(&mut self) {
        self.cells = Spans::default();
        let slots: Vec<_> = self.stands.keys().collect();
        for slot in slots {
            let range = &mut Arc::make_mut(self.stands.get_mut(&slot).expect("live range")).range;
            range.start = self.cells.alloc(range.capacity);
        }
    }

    pub fn touch(&self, slot: u32, pages: &mut BTreeSet<u32>) {
        if let Some(stand) = self.stands.get(&slot) { pages.extend(stand.halo.bricks()); }
    }

    /// Each brick of slot `slot`'s halo (none when it has no stand).
    pub fn each_halo(&self, slot: u32, mut f: impl FnMut(u32)) {
        if let Some(stand) = self.stands.get(&slot) {
            for &b in stand.halo.bricks() { f(b); }
        }
    }

    /// After reservation every resident page has at least one cell.
    pub fn page_groups(&self, b: u32) -> u32 {
        self.page_groups.get(b as usize).copied().unwrap_or(0)
    }

    pub fn page_epoch(&self) -> u64 {
        self.page_epoch
    }

    pub fn range(&self, s: u32) -> Range {
        self.stands.get(&s).map_or(Range::default(), |s| s.range)
    }

    pub fn update(&mut self, lib: &ShapeLib, old: GpuInstance, r: GpuInstance,
        dims: (u32,u32,u32), wrap: bool, capture: bool, captured: bool, bound: u32,
        dirty: &mut BTreeSet<u32>) {
        let mut stand = self.stands.remove(&r.slot).map(Arc::unwrap_or_clone).unwrap_or_default();
        for (&b,&n) in &stand.footprint {
            let page = Arc::make_mut(self.pages.get_mut(&b).expect("resident page"));
            page.stands.remove(&r.slot);
            page.bound -= n;
            dirty.insert(b);
        }
        dirty.extend(stand.halo.bricks());
        if !captured {
            stand.orphan_pages.clear();
            stand.orphan_halo.clear();
        } else if capture && !settled(&old) && old.bits & BIT_LEAVING == 0 {
            lib.add_footprint(&old, old.prev_shape, &old.prev_fill, dims, wrap,
                &mut stand.orphan_pages, &mut stand.orphan_halo);
        }
        stand.range.reserve(&mut self.cells, bound);
        if r.alive() {
            stand.footprint.clone_from(&stand.orphan_pages);
            let mut halo = stand.orphan_halo.clone();
            let leaving = r.bits & BIT_LEAVING != 0;
            let same_model = r.shape == r.prev_shape;
            if !leaving {
                let mut fill = r.fill;
                if same_model && !settled(&r) {
                    for (layer, previous) in fill.iter_mut().zip(r.prev_fill) {
                        *layer = (*layer).max(previous);
                    }
                }
                lib.add_footprint(&r, r.shape, &fill, dims, wrap, &mut stand.footprint, &mut halo);
            }
            if leaving || (!same_model && !settled(&r)) {
                lib.add_footprint(&r, r.prev_shape, &r.prev_fill, dims, wrap, &mut stand.footprint, &mut halo);
            }
            stand.halo = Halo::from_set(halo);
            dirty.extend(stand.halo.bricks());
            for (&b,&n) in &stand.footprint {
                let p = Arc::make_mut(self.pages.entry(b).or_default());
                p.stands.insert(r.slot);
                p.bound += n;
                dirty.insert(b);
            }
            self.stands.insert(r.slot, Arc::new(stand));
        } else {
            for key in stand.row_keys {
                if let Some(users) = self.users_of_row.get_mut(&key) {
                    users.remove(&r.slot);
                    if users.is_empty() { self.users_of_row.remove(&key); }
                }
            }
        }
    }

    pub fn reserve_pages(&mut self, dirty: &BTreeSet<u32>) {
        for b in dirty {
            let Some(p) = self.pages.get_mut(b) else { continue };
            // Unchanged capacity is a no-op (`Range::reserve`): no copy of a shared page.
            if p.range.capacity != p.bound {
                let p = Arc::make_mut(p);
                let groups = p.bound.div_ceil(64);
                if groups != p.range.capacity.div_ceil(64) {
                    self.page_groups.set(*b as usize, groups);
                    self.page_epoch += 1;
                }
                p.range.reserve(&mut self.bins, p.bound);
            }
            debug_assert_eq!(p.range.capacity == 0, p.stands.is_empty());
            if p.stands.is_empty() {
                self.pages.remove(b);
            }
        }
    }
}

pub(super) fn moving(lib: &ShapeLib, r: &GpuInstance) -> bool {
    !settled(r) && (r.bits & (BIT_RETURN | BIT_LEAVING) != 0 || r.shape != r.prev_shape
        || !lib.same_fill(r.shape, r.stand_id(), &r.fill, &r.prev_fill))
}

pub(super) fn geometry(lib: &ShapeLib, a: &GpuInstance, b: &GpuInstance, captured: bool) -> bool {
    let identity = |r: &GpuInstance| (r.id, r.anchor, r.shape, r.prev_shape,
        r.bits & (BIT_ALIVE | BIT_QUARTER | BIT_LEAVING | BIT_RETURN));
    if identity(a) != identity(b) { return true; }
    if !lib.same_fill(b.shape,b.stand_id(),&a.fill,&b.fill)
        || !lib.same_fill(b.prev_shape,b.stand_id(),&a.prev_fill,&b.prev_fill) { return true; }
    // Colour-only fades with the same kept cell on each side have no cell motion.
    let old_motion = moving(lib, a);
    old_motion != moving(lib, b) || ((old_motion || captured) && (a.t0 != b.t0 || settled(a) != settled(b)))
}

/// Retain this value with a submitted pick until its readback retires. Empty slots
/// have their own validity bit because stand id zero is a valid identity.
#[derive(Clone, Debug, Default)]
pub struct PlantPickMap {
    pages: std::sync::Arc<Vec<std::sync::Arc<PickPage>>>,
}

#[derive(Debug, Clone)]
struct PickPage {
    ids: [u64;256],
    live: [u64;4],
}

impl PlantPickMap {
    pub fn stand(&self, slot: u32) -> Option<u64> {
        let i = slot as usize % 256;
        let p = self.pages.get(slot as usize / 256)?;
        (p.live[i/64] & (1 << (i%64)) != 0).then_some(p.ids[i])
    }

    pub(super) fn set(&mut self, slot: u32, id: Option<u64>) {
        if self.stand(slot) == id { return; }
        let pages = std::sync::Arc::make_mut(&mut self.pages);
        let page = slot as usize / 256;
        if page >= pages.len() {
            pages.resize(page+1, std::sync::Arc::new(PickPage { ids: [0;256], live: [0;4] }));
        }
        let p = std::sync::Arc::make_mut(&mut pages[page]);
        let i = slot as usize % 256;
        let bit = 1 << (i%64);
        if let Some(id) = id {
            p.ids[i] = id;
            p.live[i/64] |= bit;
        } else {
            p.live[i/64] &= !bit;
        }
    }
}

#[cfg(test)]
mod cow_tests {
    //! APP-STALL: a copy of the ranges (a dense revision's back copy) shares every stand and
    //! page until one copy writes it; a write never shows in the other copy.
    use super::*;

    const DIMS: (u32, u32, u32) = (64, 32, 64);

    #[test]
    fn colour_row_inputs_survive_a_move_but_track_both_sides_of_a_fade() {
        let mut old = stand(5, 3);
        old.prev_shape = old.shape + 1;
        old.bits &= !BIT_SETTLED;
        let mut next = old;
        next.anchor = pack_anchor(18, 5, 3);
        next.fill[0] = 3;
        assert!(PlantRanges::same_row_inputs(&old, &next));
        next.look ^= 1 << 8;
        assert!(!PlantRanges::same_row_inputs(&old, &next));
        next = old;
        next.bits |= BIT_LEAVING;
        assert!(!PlantRanges::same_row_inputs(&old, &next));
    }

    fn lib() -> ShapeLib {
        let keys = KeyLayout { materials: 4, bands: 2, wilt_levels: 1, warm: 0, lip_material: 0 };
        let mut lib = ShapeLib::new(keys);
        lib.push(&[ShapeCell { offset: [0, 0, 0], tag: 0, material: 1, rank: 0 }], 0, None).unwrap();
        lib
    }

    fn stand(slot: u32, x: u32) -> GpuInstance {
        GpuInstance { slot, bits: BIT_ALIVE | BIT_SETTLED, anchor: pack_anchor(x, 4, 4), id: [slot, 0], ..Default::default() }
    }

    fn put(r: &mut PlantRanges, lib: &ShapeLib, old: GpuInstance, new: GpuInstance, bound: u32) {
        let mut dirty = BTreeSet::new();
        r.update(lib, old, new, DIMS, false, false, false, bound, &mut dirty);
        r.refresh_rows(lib, &new, false, false);
    }

    fn halo(r: &PlantRanges, slot: u32) -> BTreeSet<u32> {
        let mut pages = BTreeSet::new();
        r.touch(slot, &mut pages);
        pages
    }

    #[test]
    fn halo_iteration_stays_sorted_when_a_stand_grows_and_shrinks_across_brick_seams() {
        let lib = lib();
        let mut ranges = PlantRanges::default();
        let inside = stand(1, 4);
        let corner = GpuInstance { anchor: pack_anchor(7, 7, 7), ..inside };
        let visit = |ranges: &PlantRanges| {
            let mut ids = Vec::new();
            ranges.each_halo(1, |id| ids.push(id));
            ids
        };
        put(&mut ranges, &lib, GpuInstance::default(), inside, 1);
        assert_eq!(visit(&ranges), [0]);
        // A corner touches two bricks on each axis. The grid is 8 by 4 by 8.
        put(&mut ranges, &lib, inside, corner, 1);
        let front = ranges.clone();
        put(&mut ranges, &lib, corner, inside, 1);
        assert_eq!(visit(&front), [0, 1, 8, 9, 32, 33, 40, 41]);
        assert_eq!(visit(&ranges), [0]);
        put(&mut ranges, &lib, inside, GpuInstance { slot: 1, ..Default::default() }, 0);
        assert!(visit(&ranges).is_empty());
    }

    #[test]
    fn page_groups_follow_growth_and_removal_in_the_staged_copy() {
        let lib = lib();
        let mut back = PlantRanges::default();
        // One cell per stand in brick 0. Filling the last lane changes no job list.
        let dirty = BTreeSet::from([0]);
        for slot in 1..64 {
            put(&mut back, &lib, GpuInstance::default(), stand(slot, 4), 1);
        }
        back.reserve_pages(&dirty);
        let epoch = back.page_epoch();
        put(&mut back, &lib, GpuInstance::default(), stand(64, 4), 1);
        back.reserve_pages(&dirty);
        assert_eq!(back.page_epoch(), epoch);
        assert_eq!(back.page_groups(0), 1);
        let front = back.clone();
        put(&mut back, &lib, GpuInstance::default(), stand(65, 4), 1);
        back.reserve_pages(&dirty);
        assert_ne!(back.page_epoch(), epoch);
        assert_eq!((front.page_groups(0), back.page_groups(0)), (1, 2));
        let grown = back.page_epoch();
        for slot in 1..=65 {
            put(&mut back, &lib, stand(slot, 4), GpuInstance { slot, ..Default::default() }, 0);
        }
        back.reserve_pages(&dirty);
        assert_ne!(back.page_epoch(), grown);
        assert!(!back.pages.contains_key(&0));
        assert_eq!((front.page_groups(0), back.page_groups(0)), (1, 0));
    }

    #[test]
    fn a_copy_shares_until_written_and_a_write_stays_in_its_copy() {
        let lib = lib();
        let mut back = PlantRanges::default();
        let (a, b) = (stand(1, 4), stand(2, 40));
        put(&mut back, &lib, GpuInstance::default(), a, 4);
        put(&mut back, &lib, GpuInstance::default(), b, 4);
        let front = back.clone();
        assert!(Arc::ptr_eq(&front.stands[&1], &back.stands[&1]), "a copy shares its stands");
        let page_a = *front.pages.keys().find(|p| front.pages[p].stands.contains(&1)).unwrap();
        assert!(Arc::ptr_eq(&front.pages[&page_a], &back.pages[&page_a]), "a copy shares its pages");
        let (front_halo, front_range) = (halo(&front, 1), front.range(1));

        // The back moves stand 1 far along x and grows its reservation.
        let moved = stand(1, 20);
        put(&mut back, &lib, a, moved, 9);
        assert_eq!(back.range(1).capacity, 9);
        assert_eq!(front.range(1).capacity, front_range.capacity, "the front keeps its reservation");
        assert_eq!(front.range(1).start, front_range.start);
        assert_eq!(halo(&front, 1), front_halo, "the front keeps stand 1's halo");
        assert_ne!(halo(&back, 1), front_halo, "the back has the moved halo");
        assert!(front.pages[&page_a].stands.contains(&1), "the front's page still lists stand 1");
        assert!(back.pages.get(&page_a).is_none_or(|p| !p.stands.contains(&1)), "the back's page no longer does");
        // The stand the back never wrote is still one shared value.
        assert!(Arc::ptr_eq(&front.stands[&2], &back.stands[&2]));
    }

    #[test]
    fn handing_rows_over_moves_every_user_and_leaves_none() {
        let lib = lib();
        let mut front = PlantRanges::default();
        put(&mut front, &lib, GpuInstance::default(), stand(1, 4), 4);
        put(&mut front, &lib, GpuInstance::default(), stand(2, 40), 4);
        let keys: Vec<u32> = front.users_of_row.keys().copied().collect();
        assert!(!keys.is_empty(), "the stands use a row");
        let mut back = front.clone();
        back.users_of_row.clear();
        front.hand_rows_to(&mut back);
        assert!(front.users_of_row.is_empty());
        let mut touched = BTreeSet::new();
        for key in keys {
            back.touch_row(key, &mut touched);
        }
        let mut both = halo(&back, 1);
        both.extend(halo(&back, 2));
        assert_eq!(touched, both, "the receiver reaches every user of the rows it took");
    }
}

#[cfg(test)]
mod footprint_tests {
    //! APP-STALL-2: the footprint's run counting and its interior-cell halo shortcut give the
    //! same pages and halo as the cell-by-cell walk they replaced (reproduced here), on
    //! random shapes placed anywhere, the world's edges, a partial last brick and both
    //! turns of wrap included.
    use super::*;

    /// The walk before APP-STALL-2: every cell's brick and its 27 neighbours' bricks.
    fn walk(lib: &ShapeLib, r: &GpuInstance, id: u32, fill: &[u32; 4], dims: (u32, u32, u32), wrap: bool)
        -> (Footprint, BTreeSet<u32>) {
        let (w, h, d) = dims;
        let (bw, bh, _) = crate::voxel::brick_dims(w, h, d);
        let (mut pages, mut halo) = (Footprint::new(), BTreeSet::new());
        for c in lib.model(id) {
            let [dx, dy, dz] = unpack(c[0]);
            let tag = c[1] & 255;
            let layer = (tag & 15) as usize;
            if matches!(tag >> 4, 1 | 2) && layer < 4 && fill[layer] < FULL
                && threshold(r.stand_id(), [dx, dy, dz], layer) >= fill[layer] {
                continue;
            }
            let (x, z) = match r.bits & 3 { 0 => (dx, dz), 1 => (dz, -dx), 2 => (-dx, -dz), _ => (-dz, dx) };
            let y = ((r.anchor >> 12) & 1023) as i32 + dy;
            let z = (r.anchor >> 22) as i32 + z;
            if !(0..h as i32).contains(&y) || (!wrap && !(0..d as i32).contains(&z)) { continue; }
            let x = ((r.anchor & 4095) as i32 + x).rem_euclid(w as i32);
            let z = z.rem_euclid(d as i32);
            *pages.entry(crate::voxel::brick_of(w, h, x as u32, y as u32, z as u32)).or_default() += 1;
            for nz in z - 1..=z + 1 {
                for ny in y - 1..=y + 1 {
                    for nx in x - 1..=x + 1 {
                        let nx = nx.rem_euclid(w as i32) as u32;
                        let ny = ny.clamp(0, h as i32 - 1) as u32;
                        let nz = if wrap { nz.rem_euclid(d as i32) } else { nz.clamp(0, d as i32 - 1) } as u32;
                        halo.insert(nx / BRICK + bw * (ny / BRICK + bh * (nz / BRICK)));
                    }
                }
            }
        }
        (pages, halo)
    }

    #[test]
    fn the_counted_footprint_and_halo_match_the_cell_by_cell_walk() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % u64::from(n)) as u32
        };
        let keys = KeyLayout { materials: 4, bands: 2, wilt_levels: 1, warm: 0, lip_material: 0 };
        for (dims, wrap) in [((64, 32, 64), false), ((60, 30, 52), true), ((60, 30, 52), false), ((19, 13, 11), true)] {
            for _ in 0..40 {
                let mut lib = ShapeLib::new(keys);
                let mut cells = Vec::new();
                let mut seen = BTreeSet::new();
                // A walk of cells (runs through bricks, as plants do) with some jumps.
                let (mut px, mut py, mut pz) = (0i32, 0i32, 0i32);
                for _ in 0..(20 + next(200)) {
                    if next(8) == 0 {
                        (px, py, pz) = (next(30) as i32 - 15, next(20) as i32, next(30) as i32 - 15);
                    } else {
                        px += next(3) as i32 - 1;
                        py += next(3) as i32 - 1;
                        pz += next(3) as i32 - 1;
                    }
                    if seen.insert([px, py, pz]) {
                        let tag = [0x00u8, 0x10, 0x21, 0x32][next(4) as usize];
                        cells.push(ShapeCell { offset: [px, py, pz], tag, material: 1, rank: 0 });
                    }
                }
                let id = lib.push(&cells, 20, None).unwrap();
                let r = GpuInstance {
                    slot: 1,
                    bits: BIT_ALIVE | next(4),
                    anchor: pack_anchor(next(dims.0), next(dims.1), next(dims.2)),
                    id: [next(1 << 30), 7],
                    ..Default::default()
                };
                let fill = [FULL, next(FULL), FULL, next(FULL)];
                let (mut pages, mut halo) = (Footprint::new(), BTreeSet::new());
                lib.add_footprint(&r, id, &fill, dims, wrap, &mut pages, &mut halo);
                let (want_pages, want_halo) = walk(&lib, &r, id, &fill, dims, wrap);
                assert_eq!(pages, want_pages, "pages for {dims:?} wrap {wrap}");
                assert_eq!(halo, want_halo, "halo for {dims:?} wrap {wrap}");
            }
        }
    }
}
