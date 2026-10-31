//! Water: the store arithmetic and the **local exchange**, per column.
//!
//! From `cubarium-voxel`'s `water.rs` (retrain 169ae89, by the single-source trial): the store primitives'
//! arithmetic (`add_free`, `take_free`, `add_pore`, `take_pore`, `transfer`) and the
//! exchange that was `exchange_inner_with_masks` — heads from the packed full stack
//! (package H), head through submerged water ([`HEAD_PASSES`] Jacobi passes), offers
//! across four faces and down with displacement up the neighbour's void run, package P's
//! per-stack caps and Jacobi division, and the destination's acceptance. The rule now also
//! limits head propagation to confined rows and applies a deadband and floor retention;
//! the **data layout is restructured** so that each phase is a function of
//! one column:
//!
//! - the wet cells are per-column row masks ([`Field::wet`], maintained by the host's wet
//!   set) instead of an ascending list of cells, so no phase walks the grid in index
//!   order and no phase needs a sort;
//! - a column's givers are grouped into their **stacks** inside the column (a stack is a
//!   run of wet rows that share one head, package P), and a stack's totals are computed
//!   by walking its rows twice instead of storing every giver's offers, so a phase keeps
//!   nothing per giver;
//! - what a cell receives is the sum of the proposals into it times its acceptance, and a
//!   giver's loss is recomputed from its own proposals and its destinations' acceptance,
//!   so no phase writes another column's cells except by an atomic add of a proposal.
//!
//! The phases, each over columns, separated by a barrier: [`column_heads`] (A), then
//! [`column_drive_pass`] up to [`HEAD_PASSES`] times, then [`column_edges`] into the
//! proposals (B), [`column_delta`] (C), and the commit ([`commit`], D). The host drivers
//! are in [`host`]; the trial's CUDA kernels (`crates/cubarium-rules-ptx`) stayed on the
//! `rules-trial` branch.
//!
//! The phases that move water only up and down a column — fall, infiltration, drainage
//! and the water table — are per-column rules too, in [`column`](mod@column), with their drivers in
//! [`host`] (`design/handoffs/voxel-water-parallel-2026-09-24.md`).
//!
//! **Parity is statistical.** The received volume is `Σq × accept` instead of `Σ(q ×
//! accept)`, and proposals into one cell are summed in column order (or in whatever order
//! the atomics land), so a trajectory leaves the old one in the last place. Conservation
//! holds to rounding: every volume one cell loses another gains.

pub mod column;
pub mod marks;
pub use marks::Marks;
#[cfg(not(target_arch = "nvptx64"))]
pub mod host;
#[cfg(not(target_arch = "nvptx64"))]
pub mod pipes;
#[cfg(not(target_arch = "nvptx64"))]
pub mod sleep;

/// The fraction of a head difference that crosses one face in one substep. Placeholder.
pub const FLOW_PER_SUBSTEP: f64 = 0.5;

/// A cell with less than this much room left counts as full.
pub const ROOM_EPS: f64 = 1e-12;

/// How many local passes carry head through submerged water in one substep. Placeholder.
pub const HEAD_PASSES: u32 = 4;

/// Rows per mask word; tall columns use several contiguous words.
pub const MASK_ROWS: usize = 128;

// ---------------------------------------------------------------- store arithmetic

/// Credit `vol` m³ to a store holding the fraction `before` of `unit` m³, up to full:
/// the store's new fraction and the volume it actually took. `add_free` and `add_pore`.
#[inline]
pub fn fill(before: f64, vol: f64, unit: f64) -> (f64, f64) {
    let after = (before + vol / unit).min(1.0);
    (after, (after - before).max(0.0) * unit)
}

/// Debit `vol` m³ from a store holding the fraction `before` of `unit` m³, down to
/// empty: the new fraction and the volume actually taken. `take_free` and `take_pore`.
#[inline]
pub fn empty(before: f64, vol: f64, unit: f64) -> (f64, f64) {
    let after = (before - vol / unit).max(0.0);
    (after, (before - after).max(0.0) * unit)
}

/// What a `transfer` of `vol` may move: no more than the source has and the destination
/// has room for.
#[inline]
pub fn transfer_want(vol: f64, have: f64, room: f64) -> f64 {
    vol.min(have).min(room)
}

// ---------------------------------------------------------------- geometry

/// The grid's extents. A cell is `y * plane + col`, a column `z * width + x`: the
/// world's own index order. `wrap_z`: the world is a torus (WRAP-CORE), so `z` wraps as `x`
/// does and the last row's `+z` face is the seam face to row 0; false, a ring, whose `z`
/// ends are no-flow walls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub width: usize,
    pub depth: usize,
    pub height: usize,
    pub wrap_z: bool,
}

/// No neighbour (past a ring's `z` wall): [`crate::wrap::NONE`].
pub const NONE: usize = crate::wrap::NONE;

impl Grid {
    /// Words per column. A short world keeps the original one-word layout.
    #[inline]
    pub fn mask_words(&self) -> usize {
        self.height.div_ceil(MASK_ROWS)
    }

    #[inline]
    pub fn column<'a>(&self, masks: &'a [u128], col: usize) -> &'a [u128] {
        let words = self.mask_words();
        &masks[col * words..(col + 1) * words]
    }

    #[inline]
    pub fn mask_index(&self, col: usize, y: usize) -> usize {
        col * self.mask_words() + y / MASK_ROWS
    }
    #[inline]
    pub fn plane(&self) -> usize {
        self.width * self.depth
    }

    #[inline]
    pub fn cells(&self) -> usize {
        self.plane() * self.height
    }

    /// The grid's topology ([`crate::wrap::Wrap`]).
    #[inline]
    pub fn wrap(&self) -> crate::wrap::Wrap {
        crate::wrap::Wrap {
            width: self.width as u32,
            depth: self.depth as u32,
            wrap_z: self.wrap_z,
        }
    }

    /// A column's four horizontal neighbours in the exchange's face order — `x - 1`,
    /// `x + 1`, `z - 1`, `z + 1` — with [`NONE`] past a ring's `z` wall. `x` wraps, and `z`
    /// on a torus ([`crate::wrap::Wrap::neighbours4`]).
    #[inline]
    pub fn neighbours(&self, col: usize) -> [usize; 4] {
        self.wrap().neighbours4(col)
    }

    /// The column across `col`'s `+z` face: the next row, row 0 from a torus's last, [`NONE`]
    /// past a ring's back wall.
    #[inline]
    pub fn north(&self, col: usize) -> usize {
        if col + self.width < self.plane() {
            col + self.width
        } else if self.wrap_z {
            col + self.width - self.plane()
        } else {
            NONE
        }
    }

    /// The column across `col`'s `-z` face: the row before, a torus's last row from row 0,
    /// [`NONE`] past a ring's front wall.
    #[inline]
    pub fn south(&self, col: usize) -> usize {
        if col >= self.width {
            col - self.width
        } else if self.wrap_z {
            col + self.plane() - self.width
        } else {
            NONE
        }
    }
}

/// How a mask array lays out its columns' words. The drivers pick one per call — [`One`]
/// when the world is at most [`MASK_ROWS`] tall, [`Stride`] otherwise — and every
/// per-column rule is generic over it, so one body of code serves both and the one-word
/// build folds its indexing and word loops away (a world of at most 128 rows runs the
/// single-`u128` code it ran before multi-word columns).
pub trait Layout: Copy + Send + Sync {
    /// Words per column.
    fn words(self) -> usize;

    /// One column's words.
    #[inline(always)]
    fn column(self, masks: &[u128], col: usize) -> &[u128] {
        let w = self.words();
        &masks[col * w..(col + 1) * w]
    }

    /// Whether row `y` is set in one column's words ([`Layout::column`]). A row beyond
    /// the top word reads unset.
    #[inline(always)]
    fn has(self, words: &[u128], y: usize) -> bool {
        has_row(words, y)
    }

    /// The index in a mask array of the word holding row `y` of column `col`.
    #[inline(always)]
    fn index(self, col: usize, y: usize) -> usize {
        col * self.words() + y / MASK_ROWS
    }
}

/// One word per column: a world at most [`MASK_ROWS`] tall.
#[derive(Clone, Copy, Debug, Default)]
pub struct One;

impl Layout for One {
    #[inline(always)]
    fn words(self) -> usize {
        1
    }
    #[inline(always)]
    fn has(self, words: &[u128], y: usize) -> bool {
        // Every caller asks about a row of the world, so `y < MASK_ROWS` here.
        debug_assert!(y < MASK_ROWS);
        (words[0] >> y) & 1 != 0
    }
}

/// Several contiguous words per column (`height.div_ceil(MASK_ROWS)`): a taller world.
#[derive(Clone, Copy, Debug)]
pub struct Stride(pub usize);

impl Layout for Stride {
    #[inline(always)]
    fn words(self) -> usize {
        self.0
    }
}

/// Query a row in one column's words, including a row beyond the world top.
#[inline]
pub fn has_row(words: &[u128], y: usize) -> bool {
    words
        .get(y / MASK_ROWS)
        .is_some_and(|m| (m >> (y % MASK_ROWS)) & 1 != 0)
}

/// Set rows of one column, lowest first, without scanning its dry rows.
pub fn mask_rows(words: &[u128]) -> impl Iterator<Item = usize> + '_ {
    words
        .iter()
        .enumerate()
        .flat_map(|(k, &word)| column::Rows(word).map(move |y| k * MASK_ROWS + y))
}

/// Rows `y .. y + len` of a row mask.
#[inline]
pub fn run_bits(y: usize, len: usize) -> u128 {
    if len >= MASK_ROWS {
        u128::MAX
    } else {
        ((1u128 << len) - 1) << y
    }
}

/// Whether a fill counts as full.
#[inline]
pub fn is_full(free: f64) -> bool {
    free >= 1.0 - ROOM_EPS
}

// ---------------------------------------------------------------- the exchange

/// What the exchange reads: the water and geometry at the start of the substep. Cells in
/// the world's index order. Masks keep `grid.mask_words()` contiguous words per column,
/// laid out as `layout` says; word `y / MASK_ROWS`, bit `y % MASK_ROWS` identifies row `y`.
#[derive(Clone, Copy)]
pub struct Field<'a, L = Stride> {
    pub grid: Grid,
    /// The masks' layout: [`One`] for a world at most [`MASK_ROWS`] tall.
    pub layout: L,
    pub free: &'a [f64],
    /// Non-solid rows.
    pub void: &'a [u128],
    /// Soil rows (WATER-FILM): which retention depth a floor holds
    /// ([`Params::retain_soil`] over soil, [`Params::retain_rock`] over any other solid).
    /// Empty: every floor is rock.
    pub soil: &'a [u128],
    /// Per column, the lowest row of its sky-open void run, or `height` for none
    /// (PIPES): a horizontal face whose row is in both columns' sky-open runs belongs to the
    /// virtual pipes ([`pipes`](mod@pipes)), and this exchange makes no offer across it.
    /// Empty: every face is this exchange's, the rule before PIPES.
    pub sky: &'a [u32],
    /// Rows holding free water (`free > 0`).
    pub wet: &'a [u128],
    /// Wet rows that are full ([`is_full`]).
    pub full: &'a [u128],
    /// A wet cell's head, in cell units (phase A).
    pub head: &'a [f64],
    /// A wet cell's driving head: its head raised through submerged water.
    pub drive: &'a [f64],
}

/// The exchange's spreading threshold, transfer cap, deadband and floor retention depths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Package C's spreading depth in cell units: a giver shallower than this makes no
    /// horizontal offers.
    pub min_spread: f64,
    /// `Config::free_transfer_cap`: the most one face may move in one substep, cell
    /// units; zero is uncapped.
    pub transfer_cap: f64,
    /// `Config::free_flow_deadband`: the head difference, cell units, a horizontal offer
    /// needs to exceed. Zero is the rule before SLEEPING-WATER-R2 (any positive drop moves
    /// water). Above zero, level water is an exact fixed point of the exchange instead of
    /// a relaxation that goes on trading slivers forever, which is what lets settled water
    /// sleep exactly ([`sleep`](mod@sleep)).
    pub deadband: f64,
    /// `Config::film_retention_rock_m` in cell units (WATER-FILM): the depth of free water
    /// a cell standing on rock or bedrock keeps against horizontal flow. Zero is the rule
    /// before it (only [`Params::min_spread`] holds a film).
    pub retain_rock: f64,
    /// `Config::film_retention_soil_m` in cell units: the same over soil.
    pub retain_soil: f64,
}

impl Params {
    /// **The retention depth** (WATER-FILM, Wrysk 2026-10-19: "surface tension would never
    /// allow this") of row `y` of column `col`: what a cell standing on a floor — the row
    /// under it solid, or the world floor — keeps against horizontal flow, by the floor's
    /// material; zero for a cell over void (hanging or falling water, a cell over water).
    ///
    /// The giver offers sideways only when it holds more than this, and gives at most the
    /// excess, so its own flow never takes it below the depth: a level film at or under it
    /// makes no offers at all (an exact fixed point, nothing traded at the threshold), and
    /// above it only the excess spreads. Full floor-standing cells obey the same cap;
    /// water above can refill them on the next fall. It still falls, evaporates,
    /// infiltrates and is drunk; a deeper neighbour still flows into it.
    #[inline]
    pub fn retain<L: Layout>(&self, f: &Field<L>, col: usize, y: usize) -> f64 {
        if y > 0 && f.layout.has(f.layout.column(f.void, col), y - 1) {
            return 0.0;
        }
        if y > 0 && !f.soil.is_empty() && f.layout.has(f.layout.column(f.soil, col), y - 1) {
            self.retain_soil
        } else {
            self.retain_rock
        }
    }
}

#[inline]
fn cap_flux(cap: f64, q: f64) -> f64 {
    if cap > 0.0 { q.min(cap) } else { q }
}

/// **Phase A**, one column: every wet cell's head from the packed full stack it sits at
/// the foot of (package H) — per wet run, from the top down, the top cell carries its own
/// surface and each cell below carries the head of the cell above it if it is full, or
/// its own level if not. `head(cell, h)` for every wet cell; returns the column's full
/// mask.
///
/// **Head from the packed full stack** (package H, 2026-09-22): with `s` the first row at
/// or above a wet cell that is not full, its head is `s + free[s]` when row `s` is wet —
/// the partial cell capping the stack — so a partial cell is its own level. A full stack
/// capped by a dry cell, a roof or the world top keeps its top cell's own surface, the old
/// run-top answer. What H changed is a **hollow** run, wet cells that are not full stacked
/// on each other: until then every cell of it carried the run top's surface, so the
/// bottom film of a falling stack pushed at a dry neighbour with a drop the height of the
/// stack and displaced slivers up the neighbour's column (the census at 382ef3a: 78 % of
/// a shower's active wet cells, 96 % of its proposals).
#[inline]
pub fn column_heads(
    grid: Grid,
    col: usize,
    wet: u128,
    free: &[f64],
    mut head: impl FnMut(usize, f64),
) -> u128 {
    let plane = grid.plane();
    let mut full = 0u128;
    let mut m = wet;
    while m != 0 {
        let y = m.trailing_zeros() as usize;
        let run = (m >> y).trailing_ones() as usize;
        let top = y + run - 1;
        let mut at = top * plane + col;
        let f = free[at];
        let mut surface = top as f64 + f;
        if is_full(f) {
            full |= 1u128 << top;
        }
        head(at, surface);
        let mut r = top;
        while r > y {
            r -= 1;
            at -= plane;
            let f = free[at];
            if is_full(f) {
                full |= 1u128 << r;
            } else {
                surface = r as f64 + f;
            }
            head(at, surface);
        }
        m &= !run_bits(y, run);
    }
    full
}

/// Phase A over all words of a column. Wet runs continue through word boundaries.
#[inline]
pub fn column_heads_words<L: Layout>(
    grid: Grid,
    layout: L,
    col: usize,
    wet: &[u128],
    full: &mut [u128],
    free: &[f64],
    mut head: impl FnMut(usize, f64),
) {
    if layout.words() == 1 || wet[1..].iter().all(|&m| m == 0) {
        let f = column_heads(grid, col, wet[0], free, head);
        full[0] = f;
        full[1..].fill(0);
        return;
    }
    full.fill(0);
    let plane = grid.plane();
    let mut rows = mask_rows(wet).peekable();
    while let Some(bottom) = rows.next() {
        let mut top = bottom;
        while rows.peek() == Some(&(top + 1)) {
            top = rows.next().expect("peeked row");
        }
        let mut surface = top as f64 + free[top * plane + col];
        for y in (bottom..=top).rev() {
            let i = y * plane + col;
            if is_full(free[i]) {
                full[y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
            } else {
                surface = y as f64 + free[i];
            }
            head(i, surface);
        }
    }
}

/// **Confined** rows of one column: its full rows with no free surface of their own — a run
/// of full rows whose next row up is solid or past the world top (a flooded passage, the
/// water under a roof). Only these carry head through submerged water
/// ([`column_drive_pass`]). A full row under a partial cell or an open dry cell has its
/// pressure from its own column's surface, which is its head; letting it borrow a higher
/// neighbour's head as well (the rule until SLEEPING-WATER-R2) made every full cell of a
/// lake push with the highest surface within [`HEAD_PASSES`] columns against each
/// neighbour's own, so a lake whose surface varied by a thousandth of a cell traded water
/// from its deep cells up into its lower columns in every direction, every substep, and
/// never came to rest. `void` and `full` are one column's words; `out` gets the mask.
#[inline]
pub fn confined_words<L: Layout>(
    grid: Grid,
    layout: L,
    void: &[u128],
    full: &[u128],
    out: &mut [u128],
) {
    if layout.words() == 1 || full[1..].iter().all(|&m| m == 0) {
        let f = full[0];
        let mut c = 0u128;
        if f != 0 {
            let v = void[0];
            let mut m = f;
            while m != 0 {
                let y = m.trailing_zeros() as usize;
                let run = (m >> y).trailing_ones() as usize;
                let r = y + run;
                let solid = if r < MASK_ROWS {
                    (v >> r) & 1 == 0
                } else {
                    !has_row(void, r)
                };
                if r >= grid.height || solid {
                    c |= run_bits(y, run);
                }
                m &= !run_bits(y, run);
            }
        }
        out[0] = c;
        out[1..].fill(0);
        return;
    }
    out.fill(0);
    let mut rows = mask_rows(full).peekable();
    while let Some(bottom) = rows.next() {
        let mut top = bottom;
        while rows.peek() == Some(&(top + 1)) {
            top = rows.next().expect("peeked row");
        }
        let r = top + 1;
        if r >= grid.height || !has_row(void, r) {
            for y in bottom..=top {
                out[y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
            }
        }
    }
}

/// **One pass of head through submerged water**, one column: every **confined** wet cell
/// (`full` is the [`confined_words`] mask) takes the highest driving head among itself and
/// its wet horizontal neighbours on its row, read from `drive_in`. `out(cell, drive)` for
/// those cells only (the others keep their head, which the caller has in both buffers).
/// Returns whether any drive rose.
#[inline]
pub fn column_drive_pass<L: Layout>(
    grid: Grid,
    layout: L,
    col: usize,
    wet: &[u128],
    full: &[u128],
    drive_in: &[f64],
    mut out: impl FnMut(usize, f64),
) -> bool {
    let plane = grid.plane();
    let nb = grid.neighbours(col);
    let mut raised = false;
    let own_full = layout.column(full, col);
    for k in 0..layout.words() {
        let mut m = own_full[k];
        while m != 0 {
            let y = k * MASK_ROWS + m.trailing_zeros() as usize;
            m &= m - 1;
            let base = y * plane;
            let i = base + col;
            let own = drive_in[i];
            let mut h = own;
            for &n in &nb {
                if n == NONE || !layout.has(layout.column(wet, n), y) {
                    continue;
                }
                let d = drive_in[base + n];
                if d > h {
                    h = d;
                }
            }
            if h > own {
                raised = true;
            }
            out(i, h);
        }
    }
    raised
}

/// How many rows of one stack [`column_edges`] keeps offers for between its two passes.
const KEPT_ROWS: usize = 8;

/// One giver's offers before its stack's caps: the raw flux and what found room across
/// each horizontal face, and what it offers down.
#[derive(Clone, Copy, Default)]
struct RowOffers {
    q: [f64; 4],
    placed: [f64; 4],
    down: f64,
    /// What the giver may give: its water over its retention depth ([`Params::retain`]) when
    /// it offers sideways, all of it otherwise.
    give: f64,
}

/// **Displacement** up a neighbour's void run: `q` goes into the lowest cells with room at
/// or above row `y` of column `n`, inside its own void run, bottom first. The first target
/// skips rows that count as full ([`is_full`]); from there every positive sliver of room
/// takes what is left. `take(row, amount)` for each part; returns the total placed.
#[inline]
pub fn walk<L: Layout>(
    f: &Field<L>,
    n: usize,
    y: usize,
    q: f64,
    mut take: impl FnMut(usize, f64),
) -> f64 {
    let void = f.layout.column(f.void, n);
    let full = f.layout.column(f.full, n);
    // One word: the packed-word walk, the short world's whole path.
    if f.layout.words() == 1 {
        let run_len = (void[0] >> y).trailing_ones() as usize;
        if run_len == 0 {
            return 0.0;
        }
        let available = run_bits(y, run_len) & !full[0];
        if available == 0 {
            return 0.0;
        }
        let plane = f.grid.plane();
        let top = y + run_len - 1;
        let mut at = available.trailing_zeros() as usize;
        let (mut left, mut placed) = (q, 0.0);
        while left > 0.0 && at <= top {
            let room = (1.0 - f.free[at * plane + n]).max(0.0);
            if room > 0.0 {
                let t = left.min(room);
                take(at, t);
                placed += t;
                left -= t;
            }
            at += 1;
        }
        return placed;
    }
    if !has_row(void, y) {
        return 0.0;
    }
    let plane = f.grid.plane();
    let mut at = y;
    // Skip packed full rows word at a time, including a full word above `y`.
    while at < f.grid.height && has_row(void, at) && has_row(full, at) {
        let k = at / MASK_ROWS;
        let shift = at % MASK_ROWS;
        let run = ((void[k] & full[k]) >> shift).trailing_ones() as usize;
        at += run;
    }
    let mut left = q;
    let mut placed = 0.0;
    while left > 0.0 && at < f.grid.height && has_row(void, at) {
        let room = (1.0 - f.free[at * plane + n]).max(0.0);
        if room > 0.0 {
            let t = left.min(room);
            take(at, t);
            placed += t;
            left -= t;
        }
        at += 1;
    }
    placed
}

#[inline]
fn row_offers<L: Layout>(
    f: &Field<L>,
    p: &Params,
    col: usize,
    nb: &[usize; 4],
    y: usize,
) -> RowOffers {
    let plane = f.grid.plane();
    let i = y * plane + col;
    let have = f.free[i];
    let here = f.drive[i];
    let mut o = RowOffers {
        give: have,
        ..RowOffers::default()
    };
    // A giver shallower than the spreading depth offers across none of the four faces
    // (package C), and neither does one at or under its floor's retention depth
    // (WATER-FILM); both still offer downward. A floored giver over it gives only the
    // excess. (A floored cell has no room below, so it never offers down as well.)
    let keep = p.retain(f, col, y);
    if have >= p.min_spread && have > keep {
        o.give = have - keep;
        for face in 0..4 {
            let n = nb[face];
            if n == NONE || !f.layout.has(f.layout.column(f.void, n), y) {
                continue;
            }
            // Both cells open to the sky: the face is the pipes' (PIPES).
            if !f.sky.is_empty() && y >= f.sky[col] as usize && y >= f.sky[n] as usize {
                continue;
            }
            let there = if f.layout.has(f.layout.column(f.wet, n), y) {
                f.head[y * plane + n]
            } else {
                y as f64
            };
            let drop = here - there;
            if drop <= p.deadband {
                continue;
            }
            let q = cap_flux(p.transfer_cap, FLOW_PER_SUBSTEP * drop);
            o.q[face] = q;
            o.placed[face] = walk(f, n, y, q, |_, _| {});
        }
    }
    // Straight down into the cell's own room below. There is no upward push: a column
    // rises because water arriving at it is displaced up its run.
    if let Some((drop, room)) = downward_space(f, col, y) {
        let q = cap_flux(p.transfer_cap, FLOW_PER_SUBSTEP * drop).min(room);
        if q > 0.0 {
            o.down = q;
        }
    }
    o
}

// Shared by the downward offer and the shortcut: dry receivers use their row,
// never a cached head left over from water removed between exchanges.
#[inline]
fn downward_space<L: Layout>(f: &Field<L>, col: usize, y: usize) -> Option<(f64, f64)> {
    if y == 0 || !f.layout.has(f.layout.column(f.void, col), y - 1) {
        return None;
    }
    let below = (y - 1) * f.grid.plane() + col;
    let room = (1.0 - f.free[below]).max(0.0);
    let there = if f.layout.has(f.layout.column(f.wet, col), y - 1) {
        f.head[below]
    } else {
        (y - 1) as f64
    };
    let drop = f.drive[y * f.grid.plane() + col] - there;
    (drop > 0.0 && room > 0.0).then_some((drop, room))
}

// Conservative eligibility checks only: every retained offer still uses row_offers.
#[inline]
fn downward_room<L: Layout>(f: &Field<L>, col: usize, y: usize) -> bool {
    downward_space(f, col, y).is_some()
}

#[inline]
fn has_local_face<L: Layout>(
    f: &Field<L>,
    col: usize,
    nb: &[usize; 4],
    lo: usize,
    hi: usize,
) -> bool {
    // With pipes off, preserve the unfiltered path.
    if f.sky.is_empty() {
        return true;
    }
    for &n in nb {
        if n == NONE {
            continue;
        }
        let end = (hi + 1).min(f.sky[col].max(f.sky[n]) as usize);
        if end <= lo {
            continue;
        }
        let void = f.layout.column(f.void, n);
        for k in lo / MASK_ROWS..=(end - 1) / MASK_ROWS {
            let a = lo.saturating_sub(k * MASK_ROWS);
            let b = (end - k * MASK_ROWS).min(MASK_ROWS);
            let mask = (u128::MAX << a) & (u128::MAX >> (MASK_ROWS - b));
            if void[k] & mask != 0 {
                return true;
            }
        }
    }
    false
}

/// **Phase B**, one column: every proposal its wet cells make this substep, after package
/// P's caps — a stack sends across one face at most what its best single row would, its
/// rows sharing that in proportion to their offers — the Jacobi division by the number
/// of faces the stack offers across, and the giver's own stock.
/// `emit(from_row, to_col, to_row, q)`, `q` in cell units, only for `q > 0`.
#[inline]
pub fn column_edges<L: Layout>(
    f: &Field<L>,
    p: &Params,
    col: usize,
    mut emit: impl FnMut(usize, usize, usize, f64),
) {
    column_edges_inner(f, p, col, &mut emit, true);
}

#[inline]
fn column_edges_inner<L: Layout>(
    f: &Field<L>,
    p: &Params,
    col: usize,
    mut emit: impl FnMut(usize, usize, usize, f64),
    skip_pipe_owned: bool,
) {
    let plane = f.grid.plane();
    let nb = f.grid.neighbours(col);
    let can_skip = skip_pipe_owned && !f.sky.is_empty();
    let wet = f.layout.column(f.wet, col);
    let mut k = 0;
    let mut m = wet[0];
    loop {
        while m == 0 {
            k += 1;
            if k == f.layout.words() {
                return;
            }
            m = wet[k];
        }
        // One stack: from its lowest row, up while the next row is wet and shares the head.
        let s0 = k * MASK_ROWS + m.trailing_zeros() as usize;
        let mut s1 = s0;
        let mut down_room = can_skip && downward_room(f, col, s0);
        while s1 + 1 < f.grid.height
            && f.layout.has(wet, s1 + 1)
            && f.head[(s1 + 1) * plane + col] == f.head[s1 * plane + col]
        {
            s1 += 1;
            down_room |= can_skip && downward_room(f, col, s1);
        }
        k = s1 / MASK_ROWS;
        let next = s1 % MASK_ROWS + 1;
        m = if next == MASK_ROWS {
            0
        } else {
            wet[k] >> next << next
        };

        // Pipes own the open surface faces. A supported stack with no cave face
        // cannot make a local proposal, even when its surface is moving. Avoid two
        // per-cell offer passes through the whole depth of such a lake.
        if can_skip && !down_room && !has_local_face(f, col, &nb, s0, s1) {
            continue;
        }

        // The stack's totals per face, and whether its bottom cell offers down out of it.
        // Each row's offers are kept for the emitting pass while the stack is short, and
        // recomputed past that (a stack is one or two rows almost always).
        let mut kept = [RowOffers::default(); KEPT_ROWS];
        let mut placed = [0.0f64; 4];
        let mut best = [0.0f64; 4];
        let mut down = false;
        for y in s0..=s1 {
            let o = row_offers(f, p, col, &nb, y);
            if y - s0 < KEPT_ROWS {
                kept[y - s0] = o;
            }
            for face in 0..4 {
                let pl = o.placed[face];
                if pl > 0.0 {
                    placed[face] += pl;
                    if pl > best[face] {
                        best[face] = pl;
                    }
                }
            }
            if y == s0 && o.down > 0.0 {
                down = true;
            }
        }
        let mut cap = [1.0f64; 4];
        let mut faces = usize::from(down);
        for face in 0..4 {
            if placed[face] > 0.0 {
                faces += 1;
                if placed[face] > best[face] {
                    cap[face] = best[face] / placed[face];
                }
            }
        }
        let share = 1.0 / faces.max(1) as f64;

        // The rows again, now emitting.
        for y in s0..=s1 {
            let o = if y - s0 < KEPT_ROWS {
                kept[y - s0]
            } else {
                row_offers(f, p, col, &nb, y)
            };
            let have = o.give;
            let mut total = 0.0;
            for face in 0..4 {
                if o.placed[face] > 0.0 {
                    total += o.placed[face] * cap[face];
                }
            }
            total += o.down;
            if total <= 0.0 {
                continue;
            }
            let total = total * share;
            let scale = share * if total > have { have / total } else { 1.0 };
            for face in 0..4 {
                if o.placed[face] > 0.0 {
                    let k = scale * cap[face];
                    let n = nb[face];
                    walk(f, n, y, o.q[face], |to, t| {
                        let q = t * k;
                        if q > 0.0 {
                            emit(y, n, to, q);
                        }
                    });
                }
            }
            if o.down > 0.0 {
                let q = o.down * scale;
                if q > 0.0 {
                    emit(y, col, y - 1, q);
                }
            }
        }
    }
}

/// The share of what was proposed into a cell that it accepts: all of it, or its room
/// over the proposals when they overfill it together.
#[inline]
pub fn accept(proposed: f64, free: f64) -> f64 {
    let room = (1.0 - free).max(0.0);
    if proposed > room && proposed > 0.0 {
        room / proposed
    } else {
        1.0
    }
}

/// What one proposal of `q` actually moves, once its destination's acceptance is known:
/// the debit of its giver and a share of its destination's credit. For a driver that
/// keeps phase B's proposals instead of recomputing them in phase C.
#[inline]
pub fn moved(q: f64, proposed_to: f64, free_to: f64) -> f64 {
    q * accept(proposed_to, free_to)
}

/// Phase C's **credits**, one column: every touched row's proposals times its
/// acceptance, `out(cell, credit)`.
#[inline]
pub fn column_credits<L: Layout>(
    f: &Field<L>,
    col: usize,
    touched: u128,
    proposed: &[f64],
    mut out: impl FnMut(usize, f64),
) {
    let plane = f.grid.plane();
    let mut m = touched;
    while m != 0 {
        let y = m.trailing_zeros() as usize;
        m &= m - 1;
        let i = y * plane + col;
        let pr = proposed[i];
        if pr > 0.0 {
            out(i, pr * accept(pr, f.free[i]));
        }
    }
}

/// Phase C credits over all of a column's words.
#[inline]
pub fn column_credits_words<L: Layout>(
    f: &Field<L>,
    col: usize,
    touched: &[u128],
    proposed: &[f64],
    mut out: impl FnMut(usize, f64),
) {
    if f.layout.words() == 1 {
        column_credits(f, col, touched[0], proposed, out);
        return;
    }
    for y in mask_rows(touched) {
        let i = y * f.grid.plane() + col;
        let pr = proposed[i];
        if pr > 0.0 {
            out(i, pr * accept(pr, f.free[i]));
        }
    }
}

/// **Phase C**, one column: the net change of its cells. `out(cell, d)` is called with
/// every **credit** ([`column_credits`]) and every **debit** — each of the column's own
/// proposals, recomputed, times its destination's acceptance; the caller sums them per
/// cell. `touched` is the column's rows that were proposed into; `proposed` the
/// proposals, in the world's index order. A driver that kept phase B's proposals debits
/// them with [`moved`] instead of recomputing them. A one-word world's; taller ones use
/// [`column_delta_words`].
#[inline]
pub fn column_delta(
    f: &Field<One>,
    p: &Params,
    col: usize,
    touched: u128,
    proposed: &[f64],
    mut out: impl FnMut(usize, f64),
) {
    column_delta_words(
        f,
        p,
        col,
        core::slice::from_ref(&touched),
        proposed,
        &mut out,
    );
}

/// Phase C's net change over every word of a column.
#[inline]
pub fn column_delta_words<L: Layout>(
    f: &Field<L>,
    p: &Params,
    col: usize,
    touched: &[u128],
    proposed: &[f64],
    mut out: impl FnMut(usize, f64),
) {
    let plane = f.grid.plane();
    column_credits_words(f, col, touched, proposed, &mut out);
    if f.layout.column(f.wet, col).iter().all(|&m| m == 0) {
        return;
    }
    column_edges(f, p, col, |from, to_col, to_row, q| {
        let t = to_row * plane + to_col;
        let m = moved(q, proposed[t], f.free[t]);
        if m > 0.0 {
            out(from * plane + col, -m);
        }
    });
}

/// **Phase D**: a cell's new fill from its net change.
#[inline]
pub fn commit(free: f64, delta: f64) -> f64 {
    (free + delta).clamp(0.0, 1.0)
}

#[cfg(test)]
mod pipe_owned_tests;
