//! Resident plants and ground cover. The grid owns one stable slot per patch, with the four
//! layered levels side by side. A camera entry is a reference to one level, its
//! figure number and a lap translation. Ordinary entries stay in the arena.
//!
//! One vertex binding holds the two frame words, the draw-order list (room for
//! the entry cap), then the levels. Addresses are in 16-byte words, as read by
//! `fineCameraEntry`. Changing the camera never moves or rewrites a level.

use super::{CANDLE_BYTES, Cands, CoverLook, Dev, ENTRY_BYTES, EntryGpu, FineCpu, FineInstance, FinePlace, FineSink, FxHashMap,
    MeadowGrid, Model, ModelGpu, PlantTiming, Src, Toward, band, changed_span, entry_dirs,
    glow_bits, max_entries};

const LEVELS: usize = 4;
const HEADER: usize = 2;
const WORD: u64 = 16;
const DYNAMIC: u32 = u32::MAX;
// A plant's local figure fits in the low bits. Its draw's share of the
// dither travels in shift for both level fades and coarse handovers.
const PLANT: u32 = 1 << 31;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Level {
    pos: [f32; 4],
    origin: [f32; 4],
    // First palette row, first face, still + dimensions, debug level + support.
    info: [u32; 4],
}

type Patch = [Level; LEVELS];
pub(super) type CoverBounds = [(u32, u32); LEVELS];

// All four grids share a position. Keep their local planes together for
// camera walks, leaving the device's palette and face records cold.
#[derive(Clone, Copy, Default)]
struct PatchBox {
    pos: [f32; 3],
    planes: [([f32; 3], [f32; 3]); LEVELS],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct CopyRef {
    at: u32,
    local: u32,
    shift: [f32; 2],
}

const _: () = assert!(size_of::<Level>() == 48 && size_of::<CopyRef>() == 16);

fn first_level() -> u32 {
    (HEADER + max_entries()) as u32
}

// rcFineVert scales a column down to its root, which may be lower than
// the level's box. Pack its dimensions and support into two spare bit fields.
fn cover_bounds(lv: &crate::fine::Level) -> (u32, u32) {
    let [x, y, z] = lv.dims;
    if !lv.dims.into_iter().all(|d| (1..=512).contains(&d)) { return (0, 0); }
    let (mut retreat, mut tallest, mut spill) = (0, 0, 0);
    for &[voxel, material] in &lv.faces {
        let tag = (material >> 12) & 63;
        let tier = tag & 15;
        let [i, j, k] = crate::fine::word_voxel(voxel);
        if i >= x || j >= y || k >= z { return (0, 0); }
        retreat = retreat.max(tier.saturating_sub(j));
        tallest = tallest.max(tier);
        spill |= tag >> 4;
    }
    ((x | (y << 10) | (z << 20)) << 1, (retreat << 8) | (tallest << 12) | (spill << 16))
}

fn patch(inst: &FineInstance, m: &Model, gpu: &ModelGpu) -> (Patch, PatchBox) {
    let FinePlace::Meadow { pos, still, .. } = inst.place else { unreachable!("a grid patch") };
    let mut out = Patch::default();
    let mut bounds = PatchBox { pos, ..Default::default() };
    // Read face tags on the model's first resident use. Grid rebuilds, arena
    // moves and other patches of the same model reuse the local bounds.
    let packed = gpu.cover_bounds.get_or_init(|| {
        std::array::from_fn(|i| m.levels.get(i).map_or((0, 0), cover_bounds))
    });
    for (i, ((level, lv), g)) in out.iter_mut().zip(&m.levels).zip(&gpu.levels).enumerate() {
        bounds.planes[i] = box_planes(lv.origin, g.dims, lv.size);
        let (dims, support) = packed[i];
        *level = Level {
            pos: [pos[0], pos[1], pos[2], lv.size],
            origin: [lv.origin[0], lv.origin[1], lv.origin[2], m.top],
            info: [gpu.palette, g.first, u32::from(still) | dims, (band(lv.size) as u32 + 1) | support],
        };
    }
    (out, bounds)
}

impl CopyRef {
    /// Read the same physical entry as rcFinePlantVert, including after a reorder.
    pub(super) fn plant_quads(self, rows: &[EntryGpu]) -> bool {
        rows[self.at as usize].face[1] != 0
    }

    #[cfg(test)]
    fn full(self, entries: &[EntryGpu], candles: &[u32]) -> EntryGpu {
        let mut e = entries[self.at as usize];
        if self.local != DYNAMIC {
            e.k[1] = (self.local & !PLANT) as i32;
            e.cast[2..].copy_from_slice(&self.shift);
            e.grown[0][3] = (e.grown[0][3] & 0xffff) | candles[self.at as usize] << 16;
        }
        e
    }

    #[cfg(test)]
    fn level(self, patches: &[Patch]) -> &Level {
        let n = self.at as usize;
        &patches[n / LEVELS][n % LEVELS]
    }

    #[cfg(test)]
    fn position(self, l: &Level) -> [f32; 4] {
        [l.pos[0] + self.shift[0], l.pos[1], l.pos[2] + self.shift[1], l.pos[3]]
    }

    // entry_dirs for the unposed, identity axes of a cover patch.
    fn dirs(self, boxes: &[PatchBox], toward: Toward) -> u8 {
        match toward.eye_ball() {
            None => {
                let Toward::Along(d) = toward else { unreachable!("only a direction has no eye") };
                let eps = 1e-5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                direction_bits(d, [-eps; 3], [eps; 3])
            }
            Some((eye, ball)) => {
                let n = self.at as usize;
                let b = &boxes[n / LEVELS];
                let (lo, hi) = b.planes[n % LEVELS];
                // Round the lap translation before subtracting, as in a full entry.
                let [x, y, z] = b.pos;
                let rel = [eye[0] - (x + self.shift[0]), eye[1] - y, eye[2] - (z + self.shift[1])];
                if ball > 0.0 {
                    // FINE-BOOKS C4: any eye in the ball (a patch's axes are the world's).
                    direction_bits(rel, lo.map(|v| v - ball), hi.map(|v| v + ball))
                } else {
                    direction_bits(rel, lo, hi)
                }
            }
        }
    }
}

fn direction_bits(rel: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> u8 {
    let mut dirs = 0;
    for i in 0..3 {
        dirs |= (u8::from(rel[i] > lo[i]) * 2 + u8::from(rel[i] < hi[i])) << (2 * i);
    }
    dirs
}

fn box_planes(lo: [f32; 3], dims: [u32; 3], size: f32) -> ([f32; 3], [f32; 3]) {
    (lo, [0, 1, 2].map(|i| lo[i] + dims[i] as f32 * size))
}

fn box_dirs(rel: [f32; 3], origin: [f32; 4], dims: [u32; 3], size: f32) -> u8 {
    let (lo, hi) = box_planes([origin[0], origin[1], origin[2]], dims, size);
    direction_bits(rel, lo, hi)
}

// A physical plant row's camera inputs, saved on creation. Keep the exact lap
// translation and level size, without chasing animation words on every turn.
#[derive(Clone, Copy, Default)]
struct PlantBox {
    pos: [f32; 4],
    origin: [f32; 4],
    ax: [f32; 2],
    sway: Sway,
}

#[derive(Clone, Copy, Default)]
enum Sway {
    #[default]
    Still,
    Unbounded,
    Slot(f32),
}

const LIMIT: f32 = (1 << 24) as f32;

impl PlantBox {
    fn of(e: &EntryGpu) -> Self {
        // Only slot coverage and travel can change without replacing the row.
        let sway = if e.sway[2] <= 0.5 {
            Sway::Still
        } else if e.sway[0] >= 0.0 && e.sway[1] >= 1.0 / LIMIT && e.sway[1] <= LIMIT
            && e.sway[3].abs() <= LIMIT && e.origin[1].abs() <= LIMIT && e.pos[3] > 0.0
        {
            Sway::Slot(e.sway[0])
        } else {
            Sway::Unbounded
        };
        Self { pos: e.pos, origin: e.origin, ax: [e.ax[0], e.ax[2]], sway }
    }
}

// Grown copies always use plant_frame's exact quarter turns: in xz the
// model's x axis is (u, v) and its z axis is (-v, u).
// fineCornerOf moves each face centre only along world x by the signed tip
// times a clamped height share. Keep both sides anywhere inside that sweep.
// FINE-BOOKS C4: `ball`, any eye within that radius of `eye` (zero: `eye` alone); the
// quarter turns keep its length, so the box's sides move out by it.
fn grown_eye_dirs(e: &PlantBox, dims: [u32; 3], eye: [f32; 3], ball: f32, sway_bound: Option<(u32, f32)>) -> u8 {
    let [x, y, z] = [0, 1, 2].map(|i| eye[i] - e.pos[i]);
    let [u, v] = e.ax;
    let rel = [u * x + v * z, y, -v * x + u * z];
    let mut dirs = if ball > 0.0 {
        let (lo, hi) = box_planes([e.origin[0], e.origin[1], e.origin[2]], dims, e.pos[3]);
        direction_bits(rel, lo.map(|v| v - ball), hi.map(|v| v + ball))
    } else {
        box_dirs(rel, e.origin, dims, e.pos[3])
    };
    if !matches!(e.sway, Sway::Still) {
        // Outside ordinary f32 precision, retain the unconditional pair.
        let axis = if u != 0.0 { 0 } else { 2 };
        if let (Sway::Slot(slot), Some((slots, travel))) = (e.sway, sway_bound)
            && slot < slots as f32
        {
            let lo = e.origin[axis];
            let extent = dims[axis] as f32 * e.pos[3];
            // Cover rounding of local and translated centres, plus same_view's
            // 1e-6 relative eye drift while reusing a prepared frame.
            let scale = 1.0 + eye[0].abs() + e.pos[0].abs() + lo.abs() + extent + travel;
            let pad = travel + ball + 1e-5 * scale;
            if scale <= LIMIT && (rel[axis] < lo - pad || rel[axis] > lo + extent + pad) {
                return dirs;
            }
        }
        dirs |= 3 << (2 * axis);
    }
    dirs
}

/// Coalesce nearby edits. A broad rebuild costs one upload, never a queue
/// write per brick. `changed` is in instance order, deduplicated by the grid.
fn spans(changed: &[usize], mut write: impl FnMut(std::ops::Range<usize>)) {
    let Some((&first, rest)) = changed.split_first() else { return };
    let last = *changed.last().unwrap();
    if changed.len() > 128 {
        write(first..last + 1);
        return;
    }
    let (mut start, mut end) = (first, first + 1);
    for &i in rest {
        if i > end + 4 {
            write(start..end);
            start = i;
        }
        end = i + 1;
    }
    write(start..end);
}

/// Inputs to plant_frame and grown_words for one state. The slot map
/// already checks instance key and level. Compare floats by their bits,
/// including signed zero. Local figure, span and candle live outside the
/// row, and grown_words forces this state's weight to one.
#[derive(PartialEq, Eq, Debug)]
struct PlantRowKey {
    model: usize,
    lap: (i32, i32),
    root: [u32; 3],
    quarter: u8,
    plant: Option<u32>,
    exponent: u32,
    top: u32,
    id: u64,
    stride: u8,
    thins: bool,
    morph_top: u32,
    radius: u32,
    haze: u32,
    since: u32,
    look: u32,
    model_state: u8,
    fill: [u32; 4],
}

impl PlantRowKey {
    fn of(i: &FineInstance, lap: (i32, i32)) -> Self {
        let FinePlace::Grown { root, quarter, plant, exponent, top, ref morph } = i.place else { unreachable!("a grown instance") };
        let state = &morph.states[0];
        PlantRowKey {
            model: i.model, lap, root: root.map(f32::to_bits),
            quarter, plant, exponent: exponent.to_bits(), top: top.to_bits(),
            id: morph.id, stride: morph.stride, thins: morph.thins,
            morph_top: morph.top.to_bits(), radius: morph.radius.to_bits(), haze: morph.haze.to_bits(),
            since: state.since.to_bits(), look: state.look, model_state: state.model_state, fill: state.fill,
        }
    }
}

/// FINE-ROWS: what a settled row is checked by while its maker vouches for the rest
/// ([`super::PlantMorph::rev`]): the revision, and the inputs the maker does not hold.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct RowRev {
    rev: u64,
    model: usize,
    lap: (i32, i32),
    quarter: u8,
    exponent: u32,
    haze: u32,
}

impl RowRev {
    fn of(i: &FineInstance, lap: (i32, i32)) -> Self {
        let FinePlace::Grown { quarter, exponent, ref morph, .. } = i.place else { unreachable!("a grown instance") };
        RowRev { rev: morph.rev, model: i.model, lap, quarter, exponent: exponent.to_bits(), haze: morph.haze.to_bits() }
    }
}

/// FINE-ROWS: whether a row kept by its revision is also compared in full, and a stale one
/// stops the program: always in tests, and while `CUBARIUM_FINE_ROWS_CHECK` is set (read
/// once a process).
fn rows_checked_both_ways() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(test) || *ON.get_or_init(|| {
        let on = std::env::var_os("CUBARIUM_FINE_ROWS_CHECK").is_some_and(|v| !v.is_empty() && v != "0");
        if on {
            eprintln!("cubarium render core: fine plant rows kept by revision are also compared in full (CUBARIUM_FINE_ROWS_CHECK)");
        }
        on
    })
}

/// One settled draw in the previous frame, in camera order.
struct PlantSlot {
    key: u64,
    level: u8,
    at: u32,
}

/// The physical entries in the arena. Single-state plants keep their slots
/// across camera reorders and handovers. Growth chains go immediately after
/// them so changing many at once takes one write. Ordinary draws and then the
/// sun follow. No gaps: the same cap always leaves the same room for casters.
#[derive(Default)]
pub(super) struct EntryRows {
    pub(super) rows: Vec<EntryGpu>,
    plant_boxes: Vec<PlantBox>,
    /// One word per physical plant entry. Brightness changes without a new
    /// model, fade, or position, even for a camera that stands still.
    pub(super) candles: Vec<u32>,
    candles_changed: bool,
    len: usize,
    // A slot is reusable only for its instance, level, actual lap (the index
    // in the camera's lap list can move), unchanged model and shared settings.
    slots: FxHashMap<(u64, u8), usize>,
    previous: Vec<PlantSlot>,
    // From a physical slot back to its position in `previous`.
    previous_index: Vec<u32>,
    #[cfg(test)]
    slot_lookups: usize,
    owners: Vec<PlantRowKey>,
    // FINE-ROWS: beside each owner, what it was last found equal under.
    revs: Vec<RowRev>,
    // Cover models change on most frames. Check only a reused plant's own
    // model instead of searching all the owners on each of those updates.
    changed_models: Vec<bool>,
    settings: Option<([u32; 2], bool, bool, [u32; 4], bool)>,
    taken: Vec<bool>,
    dirty: Vec<usize>,
    tail: std::ops::Range<usize>,
    plants: usize,
}

impl EntryRows {
    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.plant_boxes.clear();
        self.slots.clear();
        self.previous.clear();
        self.previous_index.clear();
        self.owners.clear();
        self.revs.clear();
        self.candles.clear();
        self.changed_models.clear();
        self.len = 0;
    }

    // Accumulate puts until the next plant pass, even across a whole meadow rebuild.
    pub(super) fn invalidate_model(&mut self, model: usize) {
        if self.slots.is_empty() { return; }
        if model >= self.changed_models.len() { self.changed_models.resize(model + 1, false); }
        self.changed_models[model] = true;
    }

    // The arena copy preserves entries, but every face and palette address can move.
    pub(super) fn models_repacked(&mut self) {
        self.slots.clear();
    }

    // Every admitted plant needs exactly one physical row, including growth
    // chains. Lay out the dynamic suffix at its final offsets before filling
    // the prefix. Keep the previous contents for the dirty comparisons.
    fn begin(&mut self, plants: usize) {
        self.plants = plants;
        self.len = plants;
        self.tail = 0..0;
        self.rows.resize(self.rows.len().max(plants), EntryGpu::default());
    }

    pub(super) fn plants(&mut self, order: &[(u64, u32)], keyed: &Cands, look: &CoverLook<'_>,
        rows: &mut [EntryGpu], list: &mut [CopyRef], cpu: &mut FineCpu) {
        debug_assert_eq!(rows.len(), order.len());
        debug_assert_eq!(list.len(), order.len());
        const NEW: u32 = u32::MAX;
        const CHANGING: u32 = NEW - 1;
        let PlantTiming { window, grow_s, jitter, centre_out, glow_fade_s } = look.timing;
        let settings = ([look.period.0, look.period.1].map(f32::to_bits), look.wrap_z, look.debug,
            [window, grow_s, jitter, glow_fade_s].map(f32::to_bits), centre_out);
        if self.settings != Some(settings) {
            self.slots.clear();
            self.settings = Some(settings);
        }
        let mut settled = 0;
        // Claim survivors before assigning holes. Only the first draw for
        // a duplicate key can claim its slot. Trim to the actual count below.
        self.taken.clear();
        self.taken.resize(order.len(), false);
        // The previous draws name exactly the map's slots only when every
        // key and level was unique and the map hasn't been invalidated.
        let unique = self.previous.len() == self.slots.len();
        let mut next = 0;
        let mut hits = 0;
        for (&(_, c), copy) in order.iter().zip(list.iter_mut()) {
            let Src::Grown { inst, local, level, span, .. } = keyed.src[c as usize] else { unreachable!("a plant draw") };
            let i = &look.instances[inst as usize];
            let FinePlace::Grown { ref morph, .. } = i.place else { unreachable!("a grown instance") };
            cpu.plant_glow += u32::from(morph.glow != 1.0);
            let at = if morph.count == 1 {
                cpu.plant_handover += u32::from(morph.handover != 1.0);
                settled += 1;
                // A pan largely preserves draw order. After a gap, use the
                // map once to resume at the following old draw.
                let slot = if unique && let Some(prev) = self.previous.get(next)
                    && (prev.key, prev.level) == (i.key, level)
                {
                    next += 1;
                    hits += 1;
                    Some(prev.at as usize)
                } else {
                    let slot = self.slots.get(&(i.key, level)).copied();
                    if let Some(at) = slot {
                        next = self.previous_index[at] as usize + 1;
                    }
                    slot
                };
                match slot {
                    Some(s) if s < self.taken.len() && !self.taken[s] => {
                        self.taken[s] = true;
                        s as u32
                    }
                    _ => NEW,
                }
            } else {
                cpu.plant_growth += 1;
                CHANGING
            };
            *copy = CopyRef { at, local: PLANT | local as u32, shift: span };
        }
        #[cfg(test)]
        { self.slot_lookups = settled - hits; }
        self.taken.truncate(settled);
        let same_order = hits == settled && self.previous.len() == settled;
        if !same_order {
            // With a few departures the dense claim flags tell us which
            // keys to remove. For duplicates or a reshuffle scan the map.
            if unique && hits > self.previous.len() / 2 {
                for at in 0..self.previous.len() {
                    if at >= settled || !self.taken[at] {
                        let old = &self.previous[self.previous_index[at] as usize];
                        self.slots.remove(&(old.key, old.level));
                    }
                }
            } else {
                self.slots.retain(|_, at| *at < settled && self.taken[*at]);
            }
            self.previous.clear();
            self.previous_index.resize(settled, 0);
        }
        self.owners.truncate(settled);
        self.revs.truncate(settled);
        self.dirty.clear();
        let check = rows_checked_both_ways();
        let mut growing = settled;
        self.plant_boxes.resize(self.plants, PlantBox::default());
        self.candles_changed = self.plants > self.candles.len();
        self.candles.resize(self.plants, 0);
        let mut free = 0;
        for (&(_, c), copy) in order.iter().zip(list) {
            if copy.at == CHANGING {
                let at = growing;
                growing += 1;
                copy.at = at as u32;
                let entry = keyed.entry_at(c, look);
                self.plant_boxes[at] = PlantBox::of(&entry);
                self.candle(at, entry.grown[0][3] >> 16);
                cpu.plant_rows_checked += 1;
                if bytemuck::bytes_of(&rows[at]) != bytemuck::bytes_of(&entry) {
                    rows[at] = entry;
                    self.changed(at);
                }
                continue;
            }
            let Src::Grown { inst, level, lap, .. } = keyed.src[c as usize] else { unreachable!() };
            let i = &look.instances[inst as usize];
            let FinePlace::Grown { ref morph, .. } = i.place else { unreachable!() };
            let lap = look.laps[lap as usize];
            let short = RowRev::of(i, lap);
            // NEW and surviving slots now beyond the prefix need a hole.
            let new = copy.at as usize >= settled;
            let at = if new {
                while self.taken[free] { free += 1; }
                self.slots.insert((i.key, level), free);
                free += 1;
                free - 1
            } else {
                copy.at as usize
            };
            if !same_order {
                self.previous_index[at] = self.previous.len() as u32;
                self.previous.push(PlantSlot { key: i.key, level, at: at as u32 });
            }
            self.candle(at, glow_bits(morph.glow));
            let kept = !new && !self.changed_models.get(i.model).copied().unwrap_or(false);
            // FINE-ROWS: the maker's revision vouches for the rest of the row's inputs.
            if kept && short.rev != 0 && self.revs[at] == short {
                if check {
                    let owner = PlantRowKey::of(i, lap);
                    assert!(self.owners[at] == owner,
                        "FINE-ROWS: plant {:#x} level {level} kept its row by revision {} but its inputs changed \
                         (a stale row): kept {:?}, now {owner:?}", i.key, short.rev, self.owners[at]);
                    cpu.plant_rows_verified += 1;
                }
                continue;
            }
            cpu.plant_rows_checked += 1;
            let owner = PlantRowKey::of(i, lap);
            if kept && self.owners[at] == owner {
                self.revs[at] = short;
                continue;
            }
            copy.at = at as u32;
            if at == self.owners.len() {
                self.owners.push(owner);
                self.revs.push(short);
            } else {
                self.owners[at] = owner;
                self.revs[at] = short;
            }
            rows[at] = keyed.entry_at(c, look);
            self.plant_boxes[at] = PlantBox::of(&rows[at]);
            self.dirty.push(at);
        }
        self.changed_models.clear();
        cpu.plant_rows_made = (self.dirty.len() + self.plants - settled) as u32;
    }

    fn candle(&mut self, at: usize, bits: u32) {
        self.candles_changed |= self.candles[at] != bits;
        self.candles[at] = bits;
    }

    pub(super) fn len(&self) -> usize { self.len }

    /// Compare the dynamic tail as it is built, keeping its first through
    /// last change for one upload. Avoid copying the resident prefix.
    pub(super) fn push(&mut self, entry: EntryGpu) {
        let at = self.len;
        self.len += 1;
        if let Some(old) = self.rows.get_mut(at) {
            if bytemuck::bytes_of(old) == bytemuck::bytes_of(&entry) { return; }
            *old = entry;
        } else {
            self.rows.push(entry);
        }
        self.changed(at);
    }

    // Changed growth rows can precede an already changed animal or cover row.
    fn changed(&mut self, at: usize) {
        self.tail.start = if self.tail.is_empty() { at } else { self.tail.start.min(at) };
        self.tail.end = self.tail.end.max(at + 1);
    }

    pub(super) fn plant_dirs(&self, copy: CopyRef, rows: &[EntryGpu], dims: [u32; 3], toward: Toward, sway_bound: Option<(u32, f32)>) -> u8 {
        let at = copy.at as usize;
        match toward.eye_ball() {
            Some((eye, ball)) => grown_eye_dirs(&self.plant_boxes[at], dims, eye, ball, sway_bound),
            None => entry_dirs(&rows[at], dims, toward),
        }
    }

    /// The changed rows into the arena's entries from row `base` (FINE-BOOKS C3: the part's
    /// first; the candles are the plants', which only a list from row 0 holds).
    pub(super) fn upload(&mut self, sink: &mut impl FineSink, cpu: &mut FineCpu, base: usize) -> u64 {
        let mut bytes = 0;
        debug_assert!(base == 0 || self.plants == 0, "only a list from row 0 holds plants");
        if self.candles_changed && base == 0 {
            bytes = self.candles.len() as u64 * 4;
            debug_assert!(bytes <= CANDLE_BYTES);
            sink.write(Dev::Arena, 0, bytemuck::cast_slice(&self.candles));
        }
        bytes + self.writes(cpu, |first, rows| {
            sink.write(Dev::Arena, CANDLE_BYTES + (base + first) as u64 * ENTRY_BYTES, bytemuck::cast_slice(rows));
        })
    }

    fn writes(&mut self, cpu: &mut FineCpu, mut send: impl FnMut(usize, &[EntryGpu])) -> u64 {
        self.rows.truncate(self.len);
        self.dirty.sort_unstable();
        let mut bytes = 0;
        let mut write = |range: std::ops::Range<usize>| {
            send(range.start, &self.rows[range.clone()]);
            bytes += range.len() as u64 * ENTRY_BYTES;
            if range.start < self.plants {
                cpu.plant_rows_sent += (range.end.min(self.plants) - range.start) as u32;
                cpu.plant_writes += 1;
            }
        };
        plant_spans(&self.dirty, &mut write);
        if !self.tail.is_empty() { write(self.tail.clone()); }
        bytes
    }
}

/// Bound queue work even when edits are scattered all over the grove.
/// Skip the widest unchanged runs. A dense change takes one write.
fn plant_spans(changed: &[usize], mut write: impl FnMut(std::ops::Range<usize>)) {
    const MAX_WRITES: usize = 48;
    if changed.len() <= MAX_WRITES {
        return spans(changed, write);
    }
    let (mut start, end) = (changed[0], changed[changed.len() - 1] + 1);
    if changed.len() * 4 < end - start {
        let mut gaps: Vec<_> = changed.windows(2).filter(|w| w[1] > w[0] + 5)
            .map(|w| (w[1] - w[0], w[1])).collect();
        if gaps.len() >= MAX_WRITES {
            gaps.select_nth_unstable_by(MAX_WRITES - 1, |a, b| b.cmp(a));
            gaps.truncate(MAX_WRITES - 1);
        }
        gaps.sort_unstable_by_key(|&(_, next)| next);
        for (distance, next) in gaps {
            write(start..next - distance + 1);
            start = next;
        }
    }
    write(start..end);
}

// A patch uses a logical copy but no physical row. Keep the two indices
// distinct even though both suffixes start immediately after the trees.
fn other_directions<'a>(copies: &'a [CopyRef], rows: &'a [EntryGpu], boxes: &'a [PatchBox], plants: usize, base: usize, toward: Toward)
    -> impl Fn(usize, [u32; 3]) -> u8 + Sync + 'a
{
    move |i, dims| {
        let copy = copies[i - plants];
        if copy.local == DYNAMIC {
            entry_dirs(&rows[copy.at as usize - base - plants], dims, toward)
        } else {
            copy.dirs(boxes, toward)
        }
    }
}

/// The books of the copies' buffer ([`super::FineDevice::cover`]): the copy list, the
/// resident patches, and the buffer's size on the device.
pub(super) struct CoverData {
    size: u64,
    patches: Vec<Patch>,
    boxes: Vec<PatchBox>,
    list: Vec<CopyRef>,
    held: Vec<CopyRef>,
    /// FINE-BOOKS C3: the part's first copy position and entry row (one number: the dynamic
    /// list's copies and rows both take the last share), and whether it writes the header.
    base: u32,
    header: bool,
}

impl CoverData {
    pub(super) fn new() -> Self {
        Self {
            size: (u64::from(first_level()) * WORD).max(16),
            patches: Vec::new(),
            boxes: Vec::new(),
            list: Vec::new(),
            held: Vec::new(),
            base: 0,
            header: true,
        }
    }

    /// FINE-BOOKS C3: the part's first copy and row, and whether it writes the list's header
    /// (the static list's: its focal length and the patches' start).
    pub(super) fn set_region(&mut self, base: u32, header: bool) {
        if (base, header) != (self.base, self.header) {
            self.held.clear();
        }
        (self.base, self.header) = (base, header);
    }

    /// FINE-BOOKS C3: the device's copy list is not what was last written (the buffer was made
    /// afresh by the other list's build): the next upload writes the whole list.
    pub(super) fn forget_held(&mut self) {
        self.held.clear();
    }

    /// The first four levels of up to the frame cap of patches have resident
    /// slots. Extra levels or higher grid indices use the full entry path,
    /// so neither the draw cap nor which copies can be kept changes.
    /// The copies' buffer's size, its first making's too.
    pub(super) fn size(&self) -> u64 {
        self.size
    }

    pub(super) fn refresh(&mut self, sink: &mut impl FineSink, grid: &MeadowGrid, look: &CoverLook<'_>) -> u64 {
        let limit = max_entries();
        let changed = &grid.updated[..grid.updated.partition_point(|&i| i < limit)];
        let Some(&last_index) = changed.last() else { return 0 };
        // Retain unused slots, even after a list shrinks. A slot that becomes
        // a patch again is always among the grid's updates.
        let last = self.patches.len().max(last_index + 1);
        self.patches.resize(last, Patch::default());
        self.boxes.resize(last, PatchBox::default());
        for &i in changed {
            let inst = &look.instances[grid.first + i];
            (self.patches[i], self.boxes[i]) = patch(inst, &look.models[inst.model], &look.gpu_models[inst.model]);
        }
        let start = u64::from(first_level()) * WORD;
        let stride = size_of::<Patch>() as u64;
        let grow = start + stride * last as u64 > self.size;
        if grow {
            let room = last.next_power_of_two().min(max_entries());
            self.size = (start + stride * room as u64).max(16);
            sink.remake(Dev::Cover, self.size);
            self.held.clear();
        }
        let mut bytes = 0;
        let mut write = |range: std::ops::Range<usize>| {
            let offset = start + stride * range.start as u64;
            let data = bytemuck::cast_slice(&self.patches[range]);
            sink.write(Dev::Cover, offset, data);
            bytes += data.len() as u64;
        };
        if grow {
            write(0..last);
        } else {
            spans(changed, write);
        }
        bytes
    }

    pub(super) fn begin(&mut self, look: &CoverLook<'_>, entries: &mut EntryRows, plants: usize) {
        entries.begin(plants);
        self.list.resize(HEADER + plants, CopyRef::default());
        self.list[0] = bytemuck::cast(super::super::meadow::BANDS);
        self.list[1] = bytemuck::cast([look.focal.to_bits(), look.cover_far_px.to_bits(), u32::from(look.debug), first_level()]);
    }

    pub(super) fn push(&mut self, src: Src, first: usize, laps: &[(f32, f32)], entries: &mut EntryRows, full: impl FnOnce() -> EntryGpu) {
        if let Src::Cover { inst, local, lap, level, settled: true } = src
            && let Some(row) = (inst as usize).checked_sub(first)
            && row < self.patches.len() && usize::from(level) < LEVELS
        {
            let at = (row * LEVELS + usize::from(level)) as u32;
            let (dx, dz) = laps[lap as usize];
            self.list.push(CopyRef { at, local, shift: [dx, dz] });
        } else {
            self.list.push(CopyRef { at: self.base + entries.len() as u32, local: DYNAMIC, shift: [0.; 2] });
            entries.push(full());
        }
    }

    // The helper sees only completed references and rows. Both use global
    // addresses, so translate them only when indexing the two suffix slices.
    pub(super) fn split<'a>(&'a mut self, plants: usize, toward: Toward, rows: &'a [EntryGpu])
        -> (&'a mut [CopyRef], impl Fn(usize, [u32; 3]) -> u8 + Sync + 'a)
    {
        let (prefix, copies) = self.list[HEADER..].split_at_mut(plants);
        (prefix, other_directions(copies, rows, &self.boxes, plants, self.base as usize, toward))
    }

    pub(super) fn upload(&mut self, sink: &mut impl FineSink) -> u64 {
        let (mut from, to) = changed_span(&self.list, &self.held);
        if !self.header {
            from = from.max(HEADER);
        }
        if from < to {
            sink.write(Dev::Cover, (from as u64 + u64::from(self.base)) * WORD, bytemuck::cast_slice(&self.list[from..to]));
        }
        std::mem::swap(&mut self.held, &mut self.list);
        ((to - from) as u64) * WORD
    }

    #[cfg(test)]
    pub(super) fn uploads(&self) -> [(u64, &[u8]); 2] {
        [(0, bytemuck::cast_slice(&self.held)), (u64::from(first_level()) * WORD, bytemuck::cast_slice(&self.patches))]
    }

    /// Expand the device's two kinds of record to the same logical entries for
    /// the independent full-walk, seam and cap comparisons.
    #[cfg(test)]
    pub(super) fn logical(&self, entries: &[EntryGpu], candles: &[u32]) -> Vec<u8> {
        if self.held.is_empty() {
            return bytemuck::cast_slice(entries).to_vec();
        }
        let params: [u32; 4] = bytemuck::cast(self.held[1]);
        let mut out = Vec::new();
        let mut dynamic = 0;
        for &copy in &self.held[HEADER..] {
            if copy.local & PLANT != 0 {
                out.extend_from_slice(bytemuck::bytes_of(&copy.full(entries, candles)));
                dynamic += 1;
                continue;
            }
            let l = copy.level(&self.patches);
            let e = EntryGpu {
                pos: copy.position(l),
                ax: [1., 0., 0., 0.], ay: [0., 1., 0., 0.], az: [0., 0., 1., 0.],
                origin: l.origin,
                sway: [f32::from_bits(params[0]), (l.info[2] & 1) as f32, -2., f32::from_bits(params[1])],
                k: [-1, copy.local as i32, l.info[0] as i32, ((l.info[3] & 255) * params[2]) as i32],
                cast: bytemuck::cast(self.held[0]),
                face: [l.info[1], 0, 0, 0],
                ..Default::default()
            };
            out.extend_from_slice(bytemuck::bytes_of(&e));
        }
        out.extend_from_slice(bytemuck::cast_slice(&entries[dynamic..]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_runs_follow_the_physical_plant_rows_in_copy_order() {
        use super::super::{CameraPlan, LevelGpu, camera_draws};

        let leaf = LevelGpu {
            first: 10, faces: 12, skin: -1, spans: [0, 2, 4, 6, 8, 10, 12], dims: [2; 3],
            quad_first: 44, quads: 6, quad_spans: [0, 1, 2, 3, 4, 5, 6],
        };
        let models = [ModelGpu::new(vec![leaf], (10, 15, 0, 0))];
        let rows = [1, 1, 0, 0].map(|quad| EntryGpu { face: [10, quad, 0, 0], ..Default::default() });
        let copies = [1, 3, 2, 0].map(|at| CopyRef { at, ..Default::default() });
        let order = [4, 2, 1, 0, 3].map(|c| (Cands::pack_plant(0, 0), c));
        // The fifth copy is past the cap. The changing pair draw raw faces
        // between two settled copies using the very same model and level.
        let mut args = Vec::new();
        for cull in [false, true] {
            let groups = camera_draws(&order, &models, 4, |i| copies[i].plant_quads(&rows));
            let mut plan = CameraPlan::new(true, true);
            args.clear();
            let dirs = |_: usize, _: [u32; 3]| 1_u8 << crate::fine::DIR_ORDER[1];
            plan.record(groups, cull.then_some(&dirs), &mut args, |d| assert!(d.plant));
            let (size, start): (u32, u32) = if cull { (1, 1) } else { (6, 0) };
            assert_eq!(args, [
                [6 * size, 1, 0, 4 * (44 + start), 0],
                [12 * size, 2, 0, 4 * (10 + 2 * start), 1],
                [6 * size, 1, 0, 4 * (44 + start), 3],
            ]);
            assert_eq!((plan.whole, plan.faces), (36, 6 * u64::from(size)));
        }
    }

    #[test]
    fn plant_slots_survive_reorders_and_fades_and_refresh_their_own_changes() {
        use super::super::{PlantMorph, level_table};
        use crate::fine::{Colour, Fill, Grid, ModelSpec};

        let model = Model::build(
            &ModelSpec { name: "plant".into(), finest: 0.25, anchor: [0.; 3], levels: 2, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..8).map(|i| ([i & 1, i >> 1 & 1, i >> 2], 0, 0))),
            vec![Colour { base: [0.1, 0.3, 0.9], emit: None }],
        ).unwrap();
        let gpu_models = [(100, 11), (200, 21)].map(|(face_at, palette)| {
            ModelGpu::new(level_table(&model, face_at), (face_at, 100, palette, 1))
        });
        let models = [model.clone(), model];
        let mut instances = [3, 7, 9].map(|key| FineInstance {
            key, model: 0, place: FinePlace::Grown {
                root: [key as f32, 1., 2.], quarter: 1, plant: Some(key as u32), exponent: 1., top: 2.,
                morph: PlantMorph { id: key, ..PlantMorph::standing(0, [0; 4]) },
            },
        });
        let mut entries = EntryRows::default();
        let mut device = [EntryGpu::default(); 7];
        let mut frame_no = 0.;
        let mut candles = [0; 6];
        let mut frame = |rows: &mut EntryRows, list: &[FineInstance], draws: &[(u32, u8, u16, [f32; 2])]| {
            let look = CoverLook {
                instances: list, models: &models, gpu_models: &gpu_models,
                laps: &[(0, 0), (1, 0)], period: (32., 32.), wrap_z: false,
                focal: 1., debug: false, cover_far_px: 0., timing: PlantTiming::default(),
            };
            let mut keyed = Cands::default();
            let mut order = Vec::new();
            for (n, &(inst, level, lap, span)) in draws.iter().enumerate() {
                let key = Cands::pack_plant(0, level);
                keyed.push_plant(key, Src::Grown { inst, local: n as i32, level, lap, span }, 0., Some(inst));
                order.push((key, n as u32));
            }
            let mut cpu = FineCpu::default();
            let mut refs = vec![CopyRef::default(); order.len()];
            rows.begin(order.len());
            // An animal changes before we fill a growing row at a lower
            // address. The resulting upload must still include both.
            frame_no += 1.;
            let animal = EntryGpu { pos: [-frame_no; 4], ..Default::default() };
            rows.push(animal);
            let mut physical = std::mem::take(&mut rows.rows);
            rows.plants(&order, &keyed, &look, &mut physical[..order.len()], &mut refs, &mut cpu);
            rows.rows = physical;
            let sun = EntryGpu { pos: [99.; 4], ..Default::default() };
            rows.push(sun);
            if rows.candles_changed {
                candles[..rows.candles.len()].copy_from_slice(&rows.candles);
            }
            rows.writes(&mut cpu, |at, data| device[at..at + data.len()].copy_from_slice(data));
            assert_eq!(rows.len(), draws.len() + 2);
            assert_eq!(device[draws.len()].pos, animal.pos);
            assert_eq!(device[draws.len() + 1].pos, sun.pos);
            for (n, copy) in refs.iter().enumerate() {
                assert!((copy.at as usize) < draws.len());
                // The device's physical data plus this frame's draw words must
                // yield every byte that expanding in camera order would have.
                let full = keyed.entry_at(n as u32, &look);
                assert_eq!(bytemuck::bytes_of(&copy.full(&device, &candles)), bytemuck::bytes_of(&full));
                // The physical box must follow this copy through slot reuse,
                // including either level of a fade and the changing tail.
                let b = &rows.plant_boxes[copy.at as usize];
                let (inst, level, ..) = draws[n];
                let dims = gpu_models[list[inst as usize].model].levels[level as usize].dims;
                let eye = [full.pos[0], full.pos[1], full.pos[2]];
                assert_eq!(grown_eye_dirs(b, dims, eye, 0.0, None), entry_dirs(&full, dims, Toward::Eye(eye)));
                let eye = [20., 1., 5.];
                let still = EntryGpu { sway: [0.; 4], ..full };
                assert_eq!(grown_eye_dirs(b, dims, eye, 0.0, Some((10, 1.))), entry_dirs(&still, dims, Toward::Eye(eye)));
            }
            (cpu.plant_rows_made, cpu.plant_rows_sent, refs.iter().map(|r| r.at).collect::<Vec<_>>())
        };
        let (a, b, c) = ((0, 0, 0, [0., 1.]), (1, 0, 0, [0., 1.]), (2, 0, 0, [0., 1.]));
        let (aa, bb, cc) = ((0, 1, 0, [0., 1.]), (1, 1, 0, [0., 1.]), (2, 1, 0, [0., 1.]));
        // Keep physical slots through a gap, an arrival, a shrink and a
        // reversal. Only a gap's first survivor needs a lookup to resync.
        let initial = [a, aa, b, bb, c];
        assert_eq!(frame(&mut entries, &instances, &initial).2, [0, 1, 2, 3, 4]);
        assert_eq!(frame(&mut entries, &instances, &initial).0, 0);
        assert_eq!(entries.slot_lookups, 0);
        assert_eq!(frame(&mut entries, &instances, &[a, b, bb, c, cc]).2, [0, 2, 3, 4, 1]);
        assert_eq!(entries.slot_lookups, 2);
        assert_eq!(frame(&mut entries, &instances, &[a, b, bb, c]).2, [0, 2, 3, 1]);
        assert_eq!(entries.slot_lookups, 0);
        assert_eq!(frame(&mut entries, &instances, &[c, bb, b, a]).2, [1, 3, 2, 0]);
        assert_eq!(entries.slot_lookups, 4);
        entries.clear();
        assert_eq!(frame(&mut entries, &instances, &[a, b, c]), (3, 3, vec![0, 1, 2]));
        assert_eq!(frame(&mut entries, &instances, &[c, a, b]), (0, 0, vec![2, 0, 1]));
        assert!(!entries.candles_changed);
        for glow in [0.0, 0.5, 1.0] {
            let FinePlace::Grown { ref mut morph, .. } = instances[0].place else { unreachable!() };
            morph.glow = glow;
            // Drawn second, still physically first. Only the dimming array changes.
            assert_eq!(frame(&mut entries, &instances, &[c, a, b]), (0, 0, vec![2, 0, 1]));
            assert!(entries.candles_changed);
            assert_eq!(entries.candles, [glow_bits(glow), 0, 0]);
        }
        let fade = |x| [c, (0, 0, 0, [x, 1.]), b, (0, 1, 0, [0., x])];
        assert_eq!(frame(&mut entries, &instances, &fade(0.25)).0, 1);
        assert_eq!(frame(&mut entries, &instances, &fade(0.75)), (0, 0, vec![2, 0, 1, 3]));
        // Enter and leave a coarse handover during a level fade. Both
        // levels keep their rows, even when the fine share crosses 1.
        for alpha in [0.75, 0.5, 0.125, 1.] {
            let FinePlace::Grown { ref mut morph, .. } = instances[0].place else { unreachable!() };
            morph.handover = alpha;
            morph.glow = alpha;
            morph.states[0].weight = alpha;
            morph.states[3].since = alpha;
            let split = 0.25 * alpha;
            let draws = [c, (0, 0, 0, [split, alpha]), b, (0, 1, 0, [0., split])];
            assert_eq!(frame(&mut entries, &instances, &draws), (0, 0, vec![2, 0, 1, 3]));
        }
        let across = (2, 0, 1, [0., 1.]);
        assert_eq!(frame(&mut entries, &instances, &[across, b]), (1, 1, vec![0, 1]));
        assert_eq!(frame(&mut entries, &instances, &[c, b]).0, 1, "actual lap changed");
        // A brick arrives and leaves. Only a put of the plant model itself
        // should touch those two rows, even with more puts before the draw.
        let mut meadow = instances.to_vec();
        meadow.push(FineInstance {
            key: 12, model: 1, place: FinePlace::Meadow { pos: [0.; 3], layered: true, still: false },
        });
        entries.invalidate_model(1);
        assert_eq!(frame(&mut entries, &meadow, &[c, b]), (0, 0, vec![0, 1]));
        entries.invalidate_model(0);
        entries.invalidate_model(1);
        assert_eq!(frame(&mut entries, &instances, &[c, b]), (2, 2, vec![0, 1]));
        assert_eq!(frame(&mut entries, &instances, &[c, b]).0, 0);
        // A real growth chain still updates during and across the handover.
        for (value, alpha) in [(0.25, 0.5), (0.5, 0.5), (0.75, 1.)] {
            if let FinePlace::Grown { ref mut morph, .. } = instances[1].place {
                morph.handover = alpha;
                morph.glow = value;
                morph.count = 2;
                morph.states[0].weight = 1. - value;
                morph.states[1].since = value;
                morph.states[1].weight = value;
            }
            assert_eq!(frame(&mut entries, &instances, &[(1, 0, 0, [0., alpha]), c]), (1, 1, vec![1, 0]));
        }
        assert_eq!(frame(&mut entries, &instances, &[]), (0, 0, vec![]));
        assert_eq!(frame(&mut entries, &instances, &[a, a]), (2, 2, vec![0, 1]));
        // Duplicate identity, distinct positions. A growth row shortens the
        // prefix even when the number of draws stays the same.
        instances[2].key = instances[0].key;
        assert_eq!(frame(&mut entries, &instances, &[a, c]).2, [1, 0]);
        assert_eq!(frame(&mut entries, &instances, &[a, c, b]).2, [0, 1, 2]);
        assert_eq!(frame(&mut entries, &instances, &[b, c]).2, [1, 0]);
        assert_eq!(frame(&mut entries, &instances, &[c]).0, 0);
        for since in [0.0, -0.0, 1.0] {
            let FinePlace::Grown { ref mut morph, .. } = instances[2].place else { unreachable!() };
            morph.states[0].since = since;
            assert_eq!(frame(&mut entries, &instances, &[c]).0, 1, "first-state bits changed");
        }
        let FinePlace::Grown { ref mut morph, .. } = instances[2].place else { unreachable!() };
        morph.states[0].fill[3] = 9;
        assert_eq!(frame(&mut entries, &instances, &[c]).0, 1);
        entries.models_repacked();
        assert_eq!(frame(&mut entries, &instances, &[c]), (1, 1, vec![0]));

        // A and C share a key but have distinct roots. Lose one while B
        // starts growing mid-fade. The surviving level must move into a
        // shorter prefix while both growth rows and the sun move behind it.
        let mut settled = instances;
        if let FinePlace::Grown { ref mut morph, .. } = settled[1].place {
            *morph = PlantMorph { id: 7, glow: 0.25, ..PlantMorph::standing(0, [0; 4]) };
        }
        let b0 = (1, 0, 0, [0.5, 1.]);
        let b1 = (1, 1, 0, [0., 0.5]);
        for (left, right) in [(a, c), (c, a)] {
            frame(&mut entries, &settled, &[left, b0, right, b1]);
            frame(&mut entries, &instances, &[b0, right, b1]);
            frame(&mut entries, &settled, &[right, bb]);
        }
    }

    /// FINE-ROWS: two plant models (the second for a put), and a frame of grown draws
    /// (instance, level, lap index) through the rows into a device copy, every draw's device
    /// record checked against its full entry. Returns (rows made, rows checked in full, rows
    /// kept by revision and verified).
    struct RevRig {
        models: Vec<Model>,
        gpu_models: Vec<ModelGpu>,
        device: Vec<EntryGpu>,
        candles: Vec<u32>,
    }

    impl RevRig {
        fn new() -> Self {
            use super::super::level_table;
            use crate::fine::{Colour, Fill, Grid, ModelSpec};
            let model = Model::build(
                &ModelSpec { name: "plant".into(), finest: 0.25, anchor: [0.; 3], levels: 2, fill: Fill::Ball, rigged: false },
                Grid::from_cells((0..8).map(|i| ([i & 1, i >> 1 & 1, i >> 2], 0, 0))),
                vec![Colour { base: [0.1, 0.3, 0.9], emit: None }],
            ).unwrap();
            let gpu_models = [(100, 11), (200, 21)].map(|(face_at, palette)| {
                ModelGpu::new(level_table(&model, face_at), (face_at, 100, palette, 1))
            }).into();
            RevRig { models: vec![model.clone(), model], gpu_models, device: vec![EntryGpu::default(); 16], candles: vec![0; 16] }
        }

        fn frame(&mut self, rows: &mut EntryRows, list: &[FineInstance], draws: &[(u32, u8, u16)], timing: PlantTiming) -> (u32, u32, u32) {
            let look = CoverLook {
                instances: list, models: &self.models, gpu_models: &self.gpu_models,
                laps: &[(0, 0), (1, 0)], period: (32., 32.), wrap_z: false,
                focal: 1., debug: false, cover_far_px: 0., timing,
            };
            let mut keyed = Cands::default();
            let mut order = Vec::new();
            for (n, &(inst, level, lap)) in draws.iter().enumerate() {
                let key = Cands::pack_plant(0, level);
                keyed.push_plant(key, Src::Grown { inst, local: n as i32, level, lap, span: [0., 1.] }, 0., Some(inst));
                order.push((key, n as u32));
            }
            let mut cpu = FineCpu::default();
            let mut refs = vec![CopyRef::default(); order.len()];
            rows.begin(order.len());
            let mut physical = std::mem::take(&mut rows.rows);
            rows.plants(&order, &keyed, &look, &mut physical[..order.len()], &mut refs, &mut cpu);
            rows.rows = physical;
            if rows.candles_changed {
                self.candles[..rows.candles.len()].copy_from_slice(&rows.candles);
            }
            let device = &mut self.device;
            rows.writes(&mut cpu, |at, data| device[at..at + data.len()].copy_from_slice(data));
            for (n, copy) in refs.iter().enumerate() {
                let full = keyed.entry_at(n as u32, &look);
                assert_eq!(bytemuck::bytes_of(&copy.full(&self.device, &self.candles)), bytemuck::bytes_of(&full),
                    "draw {n} reads its whole entry from the device");
            }
            (cpu.plant_rows_made, cpu.plant_rows_checked, cpu.plant_rows_verified)
        }
    }

    fn revised(key: u64, rev: u64) -> FineInstance {
        FineInstance {
            key, model: 0, place: FinePlace::Grown {
                root: [key as f32, 1., 2.], quarter: 1, plant: Some(key as u32), exponent: 1., top: 2.,
                morph: super::super::PlantMorph { id: key, rev, ..super::super::PlantMorph::standing(0, [0; 4]) },
            },
        }
    }

    fn morph_of(i: &mut FineInstance) -> &mut super::super::PlantMorph {
        let FinePlace::Grown { morph, .. } = &mut i.place else { unreachable!() };
        morph
    }

    /// FINE-ROWS: a settled row is kept by its revision without the full comparison, and every
    /// change of its inputs, with or without a new revision from the maker, makes it again in the
    /// same frame. The test build compares every kept row in full too (`plant_rows_verified`).
    #[test]
    fn revised_rows_are_kept_without_the_full_check_and_every_change_is_made_at_once() {
        let mut rig = RevRig::new();
        let mut rows = EntryRows::default();
        let t = PlantTiming::default();
        let mut inst: Vec<_> = [3, 7, 9].into_iter().map(|k| revised(k, 100 + k)).collect();
        let all = [(0, 0, 0), (1, 0, 0), (2, 0, 0)];
        assert_eq!(rig.frame(&mut rows, &inst, &all, t), (3, 3, 0), "three new rows");
        assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 0, 3), "all kept by revision");
        // The maker moves one and gives it a new revision.
        let FinePlace::Grown { ref mut root, .. } = inst[0].place else { unreachable!() };
        root[0] += 1.;
        morph_of(&mut inst[0]).rev = 200;
        assert_eq!(rig.frame(&mut rows, &inst, &all, t), (1, 1, 2), "moved");
        // A new revision over the same inputs: checked in full, kept.
        morph_of(&mut inst[1]).rev = 201;
        assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 1, 2), "same inputs, new revision");
        assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 0, 3));
        // Inputs the pass holds, under an unchanged revision: lap, quarter, exponent, haze, model.
        let lap = [(0, 0, 0), (1, 0, 0), (2, 0, 1)];
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "a lap change");
        let FinePlace::Grown { ref mut quarter, .. } = inst[1].place else { unreachable!() };
        *quarter = 2;
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "a turn change");
        let FinePlace::Grown { ref mut exponent, .. } = inst[1].place else { unreachable!() };
        *exponent = 2.;
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "an exponent change");
        morph_of(&mut inst[0]).haze = 3.;
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "a haze change");
        inst[2].model = 1;
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "another model slot");
        // Its model put again: the slot's row is made again, revision or not.
        rows.invalidate_model(1);
        assert_eq!(rig.frame(&mut rows, &inst, &lap, t), (1, 1, 2), "its model put again");
        // A level change, then a hand-over between the two levels.
        let level = [(0, 0, 0), (1, 0, 0), (2, 1, 1)];
        assert_eq!(rig.frame(&mut rows, &inst, &level, t), (1, 1, 2), "a level change");
        let fade = [(0, 0, 0), (1, 0, 0), (2, 0, 1), (2, 1, 1)];
        assert_eq!(rig.frame(&mut rows, &inst, &fade, t), (1, 1, 3), "fading in the other level");
        assert_eq!(rig.frame(&mut rows, &inst, &fade, t), (0, 0, 4));
        // Growth: a chain's row is always built; settled again it is made under its new revision.
        let m = morph_of(&mut inst[1]);
        m.count = 2;
        m.states[1] = super::super::MorphState { look: 0, weight: 0.5, model_state: 0, fill: [5; 4], since: 0.25 };
        m.rev = 300;
        // The settled prefix shrinks to three, so the level-0 row in slot 3 moves into the
        // grower's old slot 1 (made again), beside the growth row.
        assert_eq!(rig.frame(&mut rows, &inst, &fade, t), (2, 2, 2), "growing");
        let m = morph_of(&mut inst[1]);
        m.count = 1;
        m.states[0].fill = [5; 4];
        m.rev = 301;
        assert_eq!(rig.frame(&mut rows, &inst, &fade, t), (1, 1, 3), "grown");
        // One leaves and another takes its slot.
        inst.push(revised(11, 111));
        let swap = [(3, 0, 0), (1, 0, 0), (2, 0, 1), (2, 1, 1)];
        assert_eq!(rig.frame(&mut rows, &inst, &swap, t), (1, 1, 3), "a newcomer in the slot");
        assert_eq!(rig.frame(&mut rows, &inst, &swap, t), (0, 0, 4));
        // A settings change and a cleared device make every row again.
        let slower = PlantTiming { grow_s: 0.5, ..t };
        assert_eq!(rig.frame(&mut rows, &inst, &swap, slower), (4, 4, 0), "a settings change");
        assert_eq!(rig.frame(&mut rows, &inst, &swap, slower), (0, 0, 4));
        rows.clear();
        assert_eq!(rig.frame(&mut rows, &inst, &swap, slower), (4, 4, 0), "a cleared device");
        // Without a revision every row is compared in full, as before.
        for i in &mut inst {
            morph_of(i).rev = 0;
        }
        assert_eq!(rig.frame(&mut rows, &inst, &swap, slower), (0, 4, 0), "no revision");
    }

    /// FINE-ROWS: the check catches a maker that changes a row's inputs under the old revision.
    #[test]
    #[should_panic(expected = "a stale row")]
    fn a_changed_row_under_an_old_revision_fails_loudly() {
        let mut rig = RevRig::new();
        let mut rows = EntryRows::default();
        let t = PlantTiming::default();
        let mut inst = vec![revised(3, 5), revised(7, 6)];
        let draws = [(0, 0, 0), (1, 0, 0)];
        rig.frame(&mut rows, &inst, &draws, t);
        morph_of(&mut inst[1]).states[0].fill = [9; 4];
        rig.frame(&mut rows, &inst, &draws, t);
    }

    #[test]
    fn scattered_plant_updates_are_bounded_and_dense_changes_take_one_write() {
        let mut writes = Vec::new();
        let sparse: Vec<_> = (0..200).map(|i| i * 71).collect();
        plant_spans(&sparse, |r| writes.push(r));
        assert!(writes.len() <= 48);
        assert!(writes.windows(2).all(|w| w[0].end < w[1].start));
        assert!(sparse.iter().all(|i| writes.iter().any(|r| r.contains(i))));
        writes.clear();
        plant_spans(&(0..200).step_by(2).collect::<Vec<_>>(), |r| writes.push(r));
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0], 0..199);
    }

    #[test]
    fn grown_eye_dirs_match_full_entries_at_every_turn_and_box_plane() {
        let dims = [3, 7, 5];
        for quarter in 0..4 {
            for plant in [None, Some(13)] {
                let (pos, [ax, ay, az], sway) = super::super::plant_frame([33., 4., -12.], quarter, plant, 1., 3.);
                let axis = |[x, y, z]: [f32; 3]| [x, y, z, 0.];
                let e = EntryGpu {
                    pos: [pos[0], pos[1], pos[2], 0.25], origin: [-0.5, 0., -0.25, 3.],
                    ax: axis(ax), ay: axis(ay), az: axis(az), sway, k: [-1, 0, 0, 0], ..Default::default()
                };
                // Asymmetric box, both boundary planes, interior and outside in each axis.
                for x in [-2., -0.5, 0., 0.25, 2.] {
                    for y in [-1., 0., 1., 1.75, 2.] {
                        for z in [-2., -0.25, 0., 1., 2.] {
                            let eye = [0, 1, 2].map(|i| pos[i] + ax[i] * x + ay[i] * y + az[i] * z);
                            assert_eq!(grown_eye_dirs(&PlantBox::of(&e), dims, eye, 0.0, None), entry_dirs(&e, dims, Toward::Eye(eye)));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sway_bound_keeps_both_signs_through_the_sweep_at_every_turn() {
        // The box spans [-1,1] on each axis. A three-voxel tip can bring
        // either side to an eye four voxels away, but never five.
        for quarter in 0..4 {
            let (_, [ax, ay, az], sway) = super::super::plant_frame([0.; 3], quarter, Some(2), 1., 2.);
            let axis = |[x, y, z]: [f32; 3]| [x, y, z, 0.];
            let e = EntryGpu {
                pos: [100., 2., -20., 1.], origin: [-1., -1., -1., 2.],
                ax: axis(ax), ay: axis(ay), az: axis(az), sway, k: [-1, 0, 0, 0], ..Default::default()
            };
            let pair = if quarter % 2 == 0 { 0b00_00_11 } else { 0b11_00_00 };
            for sign in [-1., 1.] {
                let b = PlantBox::of(&e);
                let dirs = |x: f32, bound| grown_eye_dirs(&b, [2; 3], [100. + sign * x, 9., 8.], 0.0, bound);
                let both = dirs(5., None);
                assert_eq!(both.count_ones(), 4);
                assert_eq!(dirs(5., Some((2, 3.))), both, "slot 2 past the written prefix");
                assert_eq!(dirs(f32::MAX, Some((3, 3.))), both, "unproven displacement");
                assert_eq!(dirs(4., Some((3, 3.))), both);
                assert_eq!(dirs(4.00001, Some((3, 3.))), both, "within reuse tolerance");
                let far = dirs(5., Some((3, 3.)));
                assert_eq!(far.count_ones(), 3);
                assert_eq!(dirs(5., Some((3, 5.))), both, "more travel with the same row");
                for sway in [[2., 0., 1., 2.], [2., 1., 1., f32::INFINITY]] {
                    let invalid = PlantBox::of(&EntryGpu { sway, ..e });
                    assert_eq!(grown_eye_dirs(&invalid, [2; 3], [100. + sign * 5., 9., 8.], 0.0, Some((3, 3.))), both);
                }
                assert_eq!(far | pair, both);
                assert_eq!(far, entry_dirs(&EntryGpu { sway: [0.; 4], ..e }, [2; 3],
                    Toward::Eye([100. + sign * 5., 9., 8.])));
            }
        }
    }

    #[test]
    fn camera_suffix_keeps_patch_and_dynamic_addresses_after_the_trees() {
        let boxes = [PatchBox::default()];
        let patch = CopyRef { at: 0, local: 7, shift: [12., 0.] };
        let copies = [patch, CopyRef { at: 3, local: DYNAMIC, shift: [0.; 2] }];
        let rows = [EntryGpu { k: [1, 0, 0, 0], ..Default::default() }];
        let eye = Toward::Eye([1., 1., 1.]);
        let dirs = other_directions(&copies, &rows, &boxes, 3, 0, eye);
        assert_eq!(dirs(3, [1; 3]), 0b10_10_01);
        // The posed animal is logical entry 4 but physical row 3.
        assert_eq!(dirs(4, [1; 3]), crate::fine::ALL_DIRS);
    }

    #[test]
    fn two_laps_share_one_level_and_cull_against_their_own_boxes() {
        let mut patches = [Patch::default(); 2];
        patches[1][2] = Level {
            pos: [3., 2., 4., 0.5], origin: [-1., 0., -1., 2.], info: [17, 29, 1, 3],
        };
        let a = CopyRef { at: 6, local: 12, shift: [0., 0.] };
        let b = CopyRef { shift: [32., -16.], ..a };
        let level = a.level(&patches);
        assert!(std::ptr::eq(level, b.level(&patches)));
        assert_eq!(b.position(level), [35., 2., -12., 0.5]);
        let dims = [4, 2, 4];
        let mut boxes = [PatchBox::default(); 2];
        boxes[1].pos = [3., 2., 4.];
        boxes[1].planes[2] = box_planes([-1., 0., -1.], dims, 0.5);
        let eye = Toward::Eye([8., 9., 0.]);
        // A faces +x, +y, -z. The translated copy faces -x, +y, +z.
        assert_eq!(a.dirs(&boxes, eye), 0b01_10_10);
        assert_eq!(b.dirs(&boxes, eye), 0b10_10_01);
        for r in [a, b] {
            let full = EntryGpu {
                pos: r.position(level), origin: level.origin, k: [-1, 12, 17, 0],
                ax: [1., 0., 0., 0.], ay: [0., 1., 0., 0.], az: [0., 0., 1., 0.],
                sway: [10., 1., -2., 0.], ..Default::default()
            };
            for toward in [eye, Toward::Eye([2., 3., 4.]), Toward::Along([0., -1., 0.25])] {
                assert_eq!(r.dirs(&boxes, toward), entry_dirs(&full, dims, toward));
            }
        }
    }

    #[test]
    fn resident_cover_bounds_survive_patch_rebuilds_until_same_slot_replacement() {
        use super::super::level_table;
        use crate::fine::pack_voxel;

        let level = |dims, faces: Vec<[u32; 2]>| crate::fine::Level {
            size: 0.25, origin: [0.; 3], dims, voxels: faces.len(), faces, skin: vec![], quads: vec![],
        };
        // The tallest column and the lowest root belong to different faces.
        let mut model = Model {
            name: "cover".into(), finest: 0.25, rigged: false, palette: vec![],
            centre: [0.; 3], radius: 1., top: 1.,
            levels: vec![
                level([2, 6, 3], vec![
                    [pack_voxel([0, 1, 2], 0), (5 | 16) << 12],
                    [pack_voxel([1, 5, 0], 0), (7 | 32) << 12],
                ]),
                level([513, 1, 1], vec![]),
                level([1; 3], vec![[pack_voxel([1, 0, 0], 0), 3 << 12]]),
                level([1, 1, 512], vec![]),
            ].into(),
        };
        let upload = |m: &Model| ModelGpu::new(level_table(m, 100), (100, 3, 11, 1));
        let instance = |x, still| FineInstance {
            key: 1, model: 0, place: FinePlace::Meadow { pos: [x, 0., 0.], layered: true, still },
        };
        let gpu = upload(&model);
        assert!(gpu.cover_bounds.get().is_none());
        let (first, _) = patch(&instance(0., false), &model, &gpu);
        let debug = band(0.25) as u32 + 1;
        let dims = (2 << 1) | (6 << 11) | (3 << 21);
        let support = (4 << 8) | (7 << 12) | (3 << 16);
        assert_eq!(first[0].info, [11, 100, dims, debug | support]);
        assert_eq!(first[1].info[2..], [0, debug]);
        assert_eq!(first[2].info[2..], [0, debug]);
        assert_eq!(first[3].info[2..], [(1 << 1) | (1 << 11) | (512 << 21), debug]);

        // Change a tag as a sentinel. Rebuilding a moved patch against the old
        // upload must not read the face again. Its still bit belongs to the patch.
        model.levels[0].faces[0][1] = 0;
        let (moved, _) = patch(&instance(4., true), &model, &gpu);
        assert_eq!(moved[0].pos[0], 4.);
        assert_eq!(moved[0].info, [11, 100, dims | 1, debug | support]);

        model.levels[0].dims[0] = 3;
        let replaced = upload(&model);
        let (next, _) = patch(&instance(4., true), &model, &replaced);
        let dims = (3 << 1) | (6 << 11) | (3 << 21);
        let support = (2 << 8) | (7 << 12) | (2 << 16);
        assert_eq!(next[0].info, [11, 100, dims | 1, debug | support]);
    }

    #[test]
    fn resident_planes_follow_each_level_at_the_box_edges() {
        use super::super::{cover_entry, level_table};
        use crate::fine::{Colour, Fill, Grid, ModelSpec};

        let mut model = Model::build(
            &ModelSpec { name: "cover".into(), finest: 0.25, anchor: [0.; 3], levels: 2, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..6).map(|i| ([i % 3, 0, i / 3], 0, 0))),
            vec![Colour { base: [0.2, 0.7, 0.3], emit: None }],
        ).unwrap();
        model.levels[1].origin = [-2., 1., 0.5];
        let gpu = ModelGpu::new(level_table(&model, 0), (0, 100, 0, 1));
        let pos = [0.1, 2., 4.];
        let inst = FineInstance { key: 1, model: 0, place: FinePlace::Meadow { pos, layered: true, still: false } };
        let (_, bounds) = patch(&inst, &model, &gpu);
        for (i, lv) in model.levels.iter().enumerate() {
            let copy = CopyRef { at: i as u32, local: 0, shift: [32., -16.] };
            let at = [pos[0] + 32., pos[1], pos[2] - 16.];
            let full = cover_entry(&model, i as u8, at, false, 1., 0, 0, false, 0, 0.);
            for fraction in [0., 0.5, 1.] {
                let eye = Toward::Eye([0, 1, 2].map(|k| at[k] + lv.origin[k] + fraction * lv.dims[k] as f32 * lv.size));
                assert_eq!(copy.dirs(&[bounds], eye), entry_dirs(&full, lv.dims, eye));
            }
        }
    }

    #[test]
    fn sparse_patch_changes_leave_the_middle_resident() {
        let mut writes = Vec::new();
        spans(&[], |r| writes.push(r));
        assert!(writes.is_empty());
        spans(&[1, 2, 1000], |r| writes.push(r));
        assert_eq!(writes, [1..3, 1000..1001]);
        let mut page = vec![0; 1001];
        for range in writes {
            page[range].fill(1);
        }
        assert_eq!(page.iter().sum::<u32>(), 3);
        let mut whole = Vec::new();
        spans(&(0..1000).collect::<Vec<_>>(), |r| whole.push(r));
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0], 0..1000);
    }

    /// FINE-ROWS-TESTS: the independent pass's tests (`resident/tests/rows_indep.rs`).
    mod rows_indep;
}
