//! A retained plant-only depth map. Close sun projections can share the reverse
//! index from receiver tiles to source bricks. Removing a brick dirties the
//! same tiles as inserting it, including the copies across either seam.
use super::raster_sun::{Frame, depth_pass};
use super::*;
use crate::wgpu_backend::life_feed::{LifeFeed, ShadowFades};
use crate::wgpu_backend::render_core::{CoreLook, ShadowRebuild, SunPath, fine_sun};
use fine_sun::{MAP, MAP_FORMAT};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Dims = (u32, u32, u32);
type Member = (u32, i32, i32);

pub(crate) fn source() -> Result<String> {
    Ok(format!(
        "{}\n{}",
        shader::compose("world.wgsl")?,
        include_str!("cached_plant.wgsl")
    ))
}

/// A list can serve a small turn of the sun. Its pages cover both extremes
/// of each slope. Rasterization still uses the actual sun and the tile scissor.
/// The padded area grows with the caster's height, never with the map size.
#[derive(Clone, Copy)]
struct CasterRange {
    a: [f32; 2],
    b: [f32; 2],
}

impl CasterRange {
    fn new(win: fine_sun::SunWindow, height: u32, pad_texels: f32) -> Self {
        let range = |slope: f32, scale: f32| {
            let d = pad_texels / (height as f32 * scale);
            [slope - d, slope + d]
        };
        Self { a: range(win.a, win.kx), b: range(win.b, win.kz) }
    }

    fn contains(&self, win: fine_sun::SunWindow) -> bool {
        self.a[0] <= win.a && win.a <= self.a[1] && self.b[0] <= win.b && win.b <= self.b[1]
    }
}

// At one height the Sun projects each x interval independently of z, and
// vice versa. Cache these short rows for the edit scans instead of projecting
// every queued page once per lap on every frame. A low sun can cross many
// more laps; keep the direct walk there so storage stays bounded.
#[derive(Default)]
struct PageSpans {
    laps: u16,
    tiles: [[u8; 2]; 16],
}

struct PageGrid {
    x: Vec<PageSpans>,
    z: Vec<PageSpans>,
}

fn page_axis(v: f32, y: f32, [lo, hi]: [f32; 2], period: u32, lap: i32, origin: f32,
    scale: f32, side: u32, row: u32) -> std::ops::Range<i32> {
    let base = v + lap as f32 * period as f32;
    // Both ends of the projected page move back as the slope grows.
    let a = tile_range(
        base - hi * y - (8. * hi).max(0.),
        base - lo * y + 8. - (8. * lo).min(0.),
        origin, scale, side,
    );
    a.start.max(0)..a.end.min(row as i32)
}

impl PageGrid {
    fn build(frame: &Frame, range: CasterRange, side: u32, (w, h, d): Dims) -> Option<Arc<Self>> {
        let win = frame.window.unwrap();
        let row = MAP / side;
        let heights = h.div_ceil(8);
        let entries = u64::from(heights) * (u64::from(w.div_ceil(8)) + u64::from(d.div_ceil(8)));
        if entries > 32_768 || frame.laps.len() > 16 || row > u8::MAX as u32 {
            return None;
        }
        let build = |period: u32, slopes, origin, scale, x| {
            let mut spans = Vec::with_capacity((period.div_ceil(8) * heights) as usize);
            for v in (0..period).step_by(8) {
                for y in (0..h).step_by(8) {
                    let mut span = PageSpans::default();
                    for (i, &(lx, lz)) in frame.laps.iter().enumerate() {
                        let r = page_axis(v as f32, y as f32, slopes, period,
                            if x { lx } else { lz }, origin, scale, side, row);
                        if !r.is_empty() {
                            span.laps |= 1 << i;
                            span.tiles[i] = [r.start as u8, r.end as u8];
                        }
                    }
                    spans.push(span);
                }
            }
            spans
        };
        Some(Arc::new(Self {
            x: build(w, range.a, win.x0, win.kx, true),
            z: build(d, range.b, win.z0, win.kz, false),
        }))
    }
}

// Growth often queues the same pages again before the renderer catches up.
// Only the first and last pending page in a block change the ordered index.
#[derive(Clone, Default)]
struct PageEdits {
    blocks: rustc_hash::FxHashMap<u32, EditBlock>,
    order: BTreeSet<u32>,
    len: usize,
}

#[derive(Clone)]
struct EditBlock {
    pending: u64,
    // A small sun turn copies the masks and shares the stamps. Removing a
    // page only clears its bit, so the two projections can drain independently.
    stamps: Arc<[u64; 64]>,
}

impl PageEdits {
    fn len(&self) -> usize {
        self.len
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn queue(&mut self, brick: u32, stamp: u64) {
        let id = brick / 64;
        let slot = brick % 64;
        let block = self.blocks.entry(id).or_insert_with(|| {
            self.order.insert(id);
            EditBlock { pending: 0, stamps: Arc::new([0; 64]) }
        });
        let bit = 1 << slot;
        if block.pending & bit == 0 {
            Arc::make_mut(&mut block.stamps)[slot as usize] = stamp;
            block.pending |= bit;
            self.len += 1;
        }
    }

    fn remove(&mut self, brick: u32) -> Option<u64> {
        let id = brick / 64;
        let slot = brick % 64;
        let block = self.blocks.get_mut(&id)?;
        let bit = 1 << slot;
        if block.pending & bit == 0 {
            return None;
        }
        let stamp = block.stamps[slot as usize];
        block.pending &= !bit;
        self.len -= 1;
        if block.pending == 0 {
            self.blocks.remove(&id);
            self.order.remove(&id);
        }
        Some(stamp)
    }

    fn pop_first(&mut self) -> Option<(u32, u64)> {
        let &id = self.order.first()?;
        let brick = id * 64 + self.blocks[&id].pending.trailing_zeros();
        self.remove(brick).map(|stamp| (brick, stamp))
    }

    fn iter(&self) -> impl Iterator<Item = (u32, u64)> {
        self.order.iter().flat_map(move |&id| {
            let block = &self.blocks[&id];
            let mut bits = block.pending;
            std::iter::from_fn(move || {
                if bits == 0 { return None; }
                let slot = bits.trailing_zeros();
                bits &= bits - 1;
                Some((id * 64 + slot, block.stamps[slot as usize]))
            })
        })
    }
}

#[test]
fn page_edits_keep_first_stamp_and_order_across_sun_turns() {
    let mut edits = PageEdits::default();
    let mut expected = BTreeMap::new();
    for (stamp, budget) in [(0, 0), (7, 1), (8, 3), (u64::MAX, 12)] {
        let other = edits.clone();
        let before = expected.clone();
        for brick in [64, 64, 130, u32::MAX] {
            assert_eq!(edits.remove(brick), expected.remove(&brick));
        }
        for brick in [u32::MAX, 130, 127, 0, 64, 63, 1, 127] {
            edits.queue(brick, stamp);
            expected.entry(brick).or_insert(stamp);
        }
        assert!(edits.iter().eq(expected.clone()));
        for _ in 0..budget {
            assert_eq!(edits.pop_first(), expected.pop_first());
        }
        assert!(other.iter().eq(before));
        assert!(edits.iter().eq(expected.clone()));
        assert_eq!(edits.len(), expected.len());
        assert_eq!(edits.is_empty(), expected.is_empty());
    }
}

struct Epoch {
    side: u32,
    row: u32,
    frame: Frame,
    map: wgpu::Texture,
    view: wgpu::TextureView,
    range: CasterRange,
    grid: Option<Arc<PageGrid>>,
    tiles: Vec<Arc<BTreeSet<Member>>>,
    dirty: Vec<bool>,
    blank: Vec<bool>,
    last_read: Vec<bool>,
    /// When each tile was first painted for this projection (the cache's paint stamp), kept
    /// while its depths stand; a tile cleared and not repainted is unpainted again.
    painted: Vec<Option<u64>>,
    cursor: usize,
    /// Every page below this one is indexed (`None`: all of them).
    next_page: Option<u32>,
    /// Pages whose casters changed since they were indexed, applied under the page limit,
    /// each with the paint stamp current when it was first queued.
    edits: PageEdits,
}

fn tile_range(lo: f32, hi: f32, origin: f32, scale: f32, side: u32) -> std::ops::Range<i32> {
    let tile = |x: f32| (x - origin) * scale / side as f32;
    tile(lo).floor() as i32..tile(hi).ceil() as i32
}

/// Pages are indexed in increasing z slabs. Exclude every row that could
/// still gain a caster from the current slab or any later one. Use the same
/// padded 8³ page bounds and rounding as page_tiles, including wrapped laps.
fn mask_unindexed_rows(frame: &Frame, b: [f32; 2], side: u32, (w, h, d): Dims, next: u32, visible: &mut [bool]) {
    let win = frame.window.unwrap();
    let first = (next / w.div_ceil(8) / h.div_ceil(8) * 8) as f32;
    let last = ((d - 1) / 8 * 8) as f32;
    let top = ((h - 1) / 8 * 8) as f32;
    let row = (MAP / side) as usize;
    for &(_, lap) in &frame.laps {
        let shift = lap as f32 * d as f32;
        let lo = first + shift - (top * b[1]).max(0.) - (8. * b[1]).max(0.);
        let hi = last + shift - (top * b[0]).min(0.) + 8. - (8. * b[0]).min(0.);
        let zs = tile_range(lo, hi, win.z0, win.kz, side);
        let start = zs.start.clamp(0, row as i32) as usize;
        let end = zs.end.clamp(0, row as i32) as usize;
        visible[start * row..end * row].fill(false);
    }
}

#[test]
fn completed_rows_exclude_all_remaining_pages_including_partial_slabs() {
    let side = MAP / 16;
    let dims: Dims = (21, 19, 59);
    let (w, h, d) = dims;
    let slab = w.div_ceil(8) * h.div_ceil(8);
    let pages = slab * d.div_ceil(8);
    for torus in [false, true] {
        for b in [-4., -0.5, 0., 0.5, 4.] {
            let frame = Frame::new(SunPath::FILTERED_MAP, dims, torus, [0.5, 1., b]).unwrap();
            let range = CasterRange::new(frame.window.unwrap(), h, if torus { side as f32 / 8. } else { 0. });
            let mut ready = vec![true; 16 * 16];
            for next in 0..pages {
                ready.fill(true);
                mask_unindexed_rows(&frame, range.b, side, dims, next, &mut ready);
                for brick in next..pages {
                    for (i, _) in Epoch::page_tiles(&frame, range, side, 16, brick, dims, None) {
                        assert!(!ready[i], "tile {i} misses {brick} from {next}, wrap={torus}, b={b}");
                    }
                }
            }
            if torus && b.abs() >= 4. {
                assert!(!ready.contains(&true), "low sun crosses the entire map");
            }
            if b == 0. {
                // The last 8-wide slab extends to 64, five beyond the
                // edge at 59. On the torus it also reaches the first row.
                assert_eq!(ready[0], !torus);
                assert!(ready[8 * 16], "the middle row has no remaining casters");
            }
        }
    }
}

#[test]
fn raised_page_wraps_to_one_opposite_corner_even_at_low_sun() {
    // One voxel per tile. This page spans x=0..8, y=8..16, z=120..128.
    // At unit slopes it lands at x=-16..0 and z=128..144. Neither edge
    // touches an unwrapped tile. Lowering the sun stretches both intervals.
    let dims = (128, 128, 128);
    let side = MAP / 128;
    let brick = 16 + 15 * 16 * 16;
    for (sun, cached, xs, zs) in [
        ([1., 1., -1.], true, 112..128, 0..16),
        ([4., 1., -2.], false, 64..104, 8..32),
    ] {
        let frame = Frame::new(SunPath::FILTERED_MAP, dims, true, sun).unwrap();
        let band = CasterRange::new(frame.window.unwrap(), dims.1, 0.);
        let grid = PageGrid::build(&frame, band, side, dims);
        assert_eq!(grid.is_some(), cached);
        let mut expected: BTreeSet<usize> = zs
            .flat_map(|z| xs.clone().map(move |x| z * 128 + x))
            .collect();
        for (tile, member) in Epoch::page_tiles(&frame, band, side, 128, brick, dims, grid.as_deref()) {
            assert_eq!(member, (brick, 1, -1));
            assert!(expected.remove(&tile), "unexpected or duplicate tile {tile} at {sun:?}");
        }
        assert!(expected.is_empty(), "missing tile {:?} at {sun:?}", expected.first());
    }
}

#[test]
fn caster_range_includes_the_swept_tiles_across_both_seams() {
    let dims: Dims = (33, 19, 39);
    let (w, h, d) = dims;
    let side = MAP / 16;
    for slopes in [[0., 1., 0.], [-1.5, 1., 0.4], [0.25, 1., -1.5]] {
        let frame = Frame::new(SunPath::FILTERED_MAP, dims, true, slopes).unwrap();
        let win = frame.window.unwrap();
        let band = CasterRange::new(win, h, side as f32 / 8.);
        let grid = PageGrid::build(&frame, band, side, dims).unwrap();
        assert!(!band.contains(fine_sun::SunWindow { a: band.a[1] + 0.01, ..win }));
        for brick in 0..w.div_ceil(8) * h.div_ceil(8) * d.div_ceil(8) {
            let covered: BTreeSet<_> = Epoch::page_tiles(&frame, band, side, 16, brick, dims, None).collect();
            let cached: BTreeSet<_> = Epoch::page_tiles(&frame, band, side, 16, brick, dims, Some(&grid)).collect();
            assert_eq!(cached, covered, "different casters for page {brick}");
            for a in [band.a[0], win.a, band.a[1]] {
                for b in [band.b[0], win.b, band.b[1]] {
                    let actual = fine_sun::SunWindow { a, b, ..win };
                    assert!(band.contains(actual));
                    let exact = CasterRange::new(actual, h, 0.);
                    for page in Epoch::page_tiles(&frame, exact, side, 16, brick, dims, None) {
                        assert!(covered.contains(&page), "missed {page:?} at {a},{b}");
                    }
                }
            }
        }
    }
}

impl Epoch {
    fn new(gpu: &Gpu, frame: Frame, side: u32, dims: Dims, share: bool, previous: Option<&Self>) -> Result<Self> {
        let scope = gpu.fault_scope();
        let map = gpu.texture(
            "retained plant depths",
            wgpu::Extent3d {
                width: MAP,
                height: MAP,
                depth_or_array_layers: 1,
            },
            wgpu::TextureDimension::D2,
            MAP_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let view = map.create_view(&Default::default());
        if let Some(fault) = scope.end() { anyhow::bail!("retained plant depths: {fault}"); }
        let row = MAP / side;
        let count = (row * row) as usize;
        let win = frame.window.unwrap();
        // A torus keeps the same map origin and scale when the sun moves.
        // Never shift an old range with the sun: the lists still cover the
        // original endpoints, however many small turns have used them.
        let reuse = previous.filter(|e| {
            let w = e.frame.window.unwrap();
            share && e.next_page.is_none() && e.side == side && e.frame.laps == frame.laps
                && (w.x0, w.z0, w.kx, w.kz) == (win.x0, win.z0, win.kx, win.kz)
                && e.range.contains(win)
        });
        let (range, tiles, edits, next_page) = if let Some(e) = reuse {
            (e.range, e.tiles.clone(), e.edits.clone(), None)
        } else {
            let pad = if share { side as f32 / 8. } else { 0. };
            let range = CasterRange::new(win, dims.1, pad);
            (range, vec![Arc::new(BTreeSet::new()); count], PageEdits::default(), Some(0))
        };
        let grid = match reuse {
            Some(e) => e.grid.clone(),
            None => PageGrid::build(&frame, range, side, dims),
        };
        let dirty = tiles.iter().map(|t| !t.is_empty()).collect();
        Ok(Self {
            side,
            row,
            frame,
            view,
            map,
            range,
            grid,
            tiles,
            dirty,
            blank: vec![true; count],
            last_read: vec![false; count],
            painted: vec![None; count],
            cursor: 0,
            next_page,
            edits,
        })
    }

    /// A page's casters changed. A page the indexing has not reached yet is left to it.
    fn queue(&mut self, brick: u32, stamp: u64) {
        if self.next_page.is_none_or(|next| brick < next) {
            self.edits.queue(brick, stamp);
        }
    }

    /// Re-index up to `budget` changed pages; how many.
    fn apply(&mut self, dims: Dims, pages: &BTreeMap<u32, u32>, budget: usize) -> usize {
        let mut n = 0;
        while n < budget {
            let Some((brick, queued)) = self.edits.pop_first() else { break };
            self.touch(brick, pages.contains_key(&brick), dims, Some(queued));
            n += 1;
        }
        n
    }

    /// Re-index the selected queued pages and return the number applied.
    fn apply_these(&mut self, dims: Dims, pages: &BTreeMap<u32, u32>, bricks: &[u32]) -> usize {
        let mut n = 0;
        for &brick in bricks {
            if let Some(queued) = self.edits.remove(brick) {
                self.touch(brick, pages.contains_key(&brick), dims, Some(queued));
                n += 1;
            }
        }
        n
    }

    /// Queued pages that keep this projection from being shown: each reaches a visible tile
    /// not yet painted for it, or was queued before that tile's first paint. An edit queued
    /// after a tile's first paint does not block; it carries over as the shown map's do.
    fn blocking(&self, dims: Dims, visible: &[bool]) -> impl Iterator<Item = u32> {
        self.edits.iter().filter(move |&(brick, queued)| {
            Self::page_tiles(&self.frame, self.range, self.side, self.row, brick, dims, self.grid.as_deref())
                .any(|(i, _)| visible[i] && self.painted[i].is_none_or(|first| queued < first))
        }).map(|(brick, _)| brick)
    }

    /// The sun's displacement from this projection, map texels at the world's height.
    fn drift(&self, sun: &fine_sun::SunWindow, height: u32) -> f32 {
        let old = self.frame.window.unwrap();
        ((old.a - sun.a).abs() * old.kx).max((old.b - sun.b).abs() * old.kz) * height as f32
    }

    /// Visible tiles still owed a repaint.
    fn owed(&self, visible: &[bool]) -> usize {
        visible.iter().zip(&self.dirty).filter(|(v, d)| **v && **d).count()
    }

    /// Visible tiles owed their first paint for this projection (a tile with no casters owes none).
    fn unpainted(&self, visible: &[bool]) -> usize {
        (0..visible.len()).filter(|&i| visible[i] && self.dirty[i] && self.painted[i].is_none()).count()
    }

    fn index(&mut self, dims: Dims, pages: &BTreeMap<u32, u32>, budget: usize) -> usize {
        let Some(start) = self.next_page else {
            return 0;
        };
        if budget == 0 {
            return 0;
        }
        let mut keys = pages.range(start..).map(|(&id, _)| id);
        let mut n = 0;
        for id in keys.by_ref().take(budget) {
            self.touch(id, true, dims, None);
            n += 1;
        }
        self.next_page = keys.next();
        n
    }

    fn page_tiles<'a>(frame: &'a Frame, range: CasterRange, side: u32, row: u32, brick: u32,
        (w, h, d): Dims, grid: Option<&'a PageGrid>) -> impl Iterator<Item = (usize, Member)> + 'a {
        let win = frame.window.unwrap();
        let bw = w.div_ceil(8);
        let bh = h.div_ceil(8);
        let x = brick % bw;
        let y = brick / bw % bh;
        let z = brick / bw / bh;
        let spans = grid.map(|g| (&g.x[(x * bh + y) as usize], &g.z[(z * bh + y) as usize]));
        let mut mask = spans.map_or(0, |(xs, zs)| xs.laps & zs.laps);
        let mut direct = frame.laps.iter();
        std::iter::from_fn(move || {
            if let Some((xs, zs)) = spans {
                if mask == 0 { return None; }
                let i = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let tiles = |[lo, hi]: [u8; 2]| i32::from(lo)..i32::from(hi);
                Some((frame.laps[i], tiles(xs.tiles[i]), tiles(zs.tiles[i])))
            } else {
                let &(lx, lz) = direct.next()?;
                let y = (y * 8) as f32;
                let xs = page_axis((x * 8) as f32, y, range.a, w, lx, win.x0, win.kx, side, row);
                let zs = page_axis((z * 8) as f32, y, range.b, d, lz, win.z0, win.kz, side, row);
                Some(((lx, lz), xs, zs))
            }
        }).flat_map(move |((lx, lz), xs, zs)| {
            zs.flat_map(move |tz| xs.clone().map(move |tx| ((tz * row as i32 + tx) as usize, (brick, lx, lz))))
        })
    }

    fn touch(&mut self, brick: u32, present: bool, dims: Dims, queued: Option<u64>) {
        for (i, key) in Self::page_tiles(&self.frame, self.range, self.side, self.row, brick, dims, self.grid.as_deref()) {
            let set = &mut self.tiles[i];
            self.dirty[i] = true;
            // Most growth edits keep a page in its old tiles. Share their
            // membership until an insertion or removal really changes it.
            if Arc::strong_count(set) > 1 && set.contains(&key) == present {
                continue;
            }
            if present {
                // A draw uses the latest records for known pages. A new page queued
                // before that first draw was absent from its list of casters. Require
                // another draw before the map can replace the one on screen.
                if Arc::make_mut(set).insert(key)
                    && let (Some(edit), Some(first)) = (queued, self.painted[i])
                    && edit < first
                {
                    self.painted[i] = None;
                }
            } else {
                Arc::make_mut(set).remove(&key);
            }
        }
    }

    fn apply_returning(&mut self, dims: Dims, pages: &BTreeMap<u32, u32>, returning: &[bool]) -> usize {
        let edits: Vec<_> = self.edits.iter().map(|(brick, _)| brick).filter(|&brick| {
            Self::page_tiles(&self.frame, self.range, self.side, self.row, brick, dims, self.grid.as_deref()).any(|(i, _)| returning[i])
        }).collect();
        self.apply_these(dims, pages, &edits)
    }

    fn visible(&self, view: &CoreView, (_, h, d): Dims, torus: bool) -> Vec<bool> {
        let win = self.frame.window.unwrap();
        let mut result = vec![false; self.tiles.len()];
        let Some((xs, zs)) = crate::wgpu_backend::mesh_core::projected_extents(
            view,
            h as f32,
            (!torus).then_some(d as f32),
            1.,
            [win.a, win.b],
        ) else {
            return result;
        };
        let indices = |span: [f64; 2], origin, scale: f32, wraps| {
            // The outer bilinear taps can cross the nominal receiver extent.
            let half_texel = 0.5 / scale;
            let r = tile_range(
                span[0] as f32 - half_texel,
                span[1] as f32 + half_texel,
                origin,
                scale,
                self.side,
            );
            if wraps {
                (r.start..r.end.min(r.start.saturating_add(self.row as i32)))
                    .map(|i| i.rem_euclid(self.row as i32))
                    .collect::<Vec<_>>()
            } else {
                (r.start.max(0)..r.end.min(self.row as i32)).collect()
            }
        };
        let x = indices(xs, win.x0, win.kx, true);
        for z in indices(zs, win.z0, win.kz, torus) {
            for &tx in &x {
                result[(z * self.row as i32 + tx) as usize] = true;
            }
        }
        result
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    pub(crate) pending: bool,
    feed: Option<crate::wgpu_backend::life_feed::ShadowJournal>,
    filtered: bool,
    fades: ShadowFades,
    fade_step: Option<i64>,
    records: Option<wgpu::Buffer>,
    revision: Option<u64>,
    excluded: u32,
    pages: BTreeMap<u32, u32>,
    front: Option<Epoch>,
    back: Option<Epoch>,
    // Queue writes run before either pass. Give each pass its own vertex buffer,
    // kept across projection swaps and rewritten once per submitted frame.
    front_jobs: Option<wgpu::Buffer>,
    back_jobs: Option<wgpu::Buffer>,
    settings: Option<(i32, bool, u32)>,
    /// Counts painting frames: a queued edit carries the stamp current when it was queued, a
    /// painted tile the stamp of its first paint, so "queued before the paint" is `<`.
    stamp: u64,
}

impl Cache {
    pub(in crate::wgpu_backend::render_core) fn pause(&mut self) {
        // Night owes no frames. Keep the edits and depths, and mark their next use as a return.
        self.pending = false;
        if let Some(e) = &mut self.front {
            e.last_read.fill(false);
        }
    }

    #[cfg(test)]
    pub(crate) fn plant_depth(&self) -> (&wgpu::Texture, f32) {
        let front = self.front.as_ref().unwrap();
        (&front.map, front.frame.window.unwrap().a)
    }

    #[cfg(test)]
    pub(crate) fn building_indexed_pages(&self) -> usize {
        let epoch = self.back.as_ref().expect("projection under construction");
        epoch.tiles.iter().flat_map(|tile| tile.iter()).map(|member| member.0).collect::<BTreeSet<_>>().len()
    }

    pub(crate) fn sync(&mut self, feed: &LifeFeed, mask: u32, filtered: bool) {
        let (id, rev, records) = feed.shadow_inputs();
        self.records = Some(records.clone());
        let reset = self
            .feed
            .as_ref()
            .is_none_or(|old| !std::sync::Arc::ptr_eq(old, id))
            || self.excluded != mask
            || self.filtered != filtered;
        if !reset && self.revision == Some(rev) {
            return;
        }
        let claims = feed.shadow_changes(self.revision.filter(|_| !reset));
        let full = claims.is_none();
        if filtered {
            feed.shadow_fades(mask, &mut self.fades);
        } else {
            self.fades.clear();
        }
        if full {
            self.front = None;
            self.back = None;
            self.pages.clear();
        }
        let stamp = self.stamp;
        let mut change = |brick| {
            let n = feed.shadow_page_capacity(brick, mask);
            if n != 0 {
                self.pages.insert(brick, n);
            } else if self.pages.remove(&brick).is_none() {
                return;
            }
            for e in self.front.iter_mut().chain(&mut self.back) {
                e.queue(brick, stamp);
            }
        };
        if full {
            feed.shadow_pages().for_each(change);
        } else {
            for brick in claims.unwrap_or_default() {
                change(brick);
            }
        }
        self.feed = Some(id.clone());
        self.filtered = filtered;
        self.excluded = mask;
        self.revision = Some(rev);
    }

    pub(crate) fn invalidate(
        &mut self,
        terrain: crate::wgpu_backend::render_core::TerrainChange,
        dims: Dims,
        wrap_z: bool,
    ) {
        use crate::wgpu_backend::render_core::TerrainChange;
        if let TerrainChange::Cells(boxes) = terrain {
            let (w, h, d) = dims;
            let bricks = |r: &std::ops::Range<u32>, n: u32, wrap: bool| {
                let lo = i64::from(r.start) - 1;
                let hi = (i64::from(r.end) + 1).min(lo + i64::from(n));
                (lo..hi)
                    .filter_map(|v| {
                        (wrap || (0..i64::from(n)).contains(&v))
                            .then(|| (v.rem_euclid(i64::from(n)) as u32) / 8)
                    })
                    .collect::<BTreeSet<_>>()
            };
            let mut changed = BTreeSet::new();
            for b in boxes {
                let xs = bricks(&b.x, w, true);
                let ys = bricks(&b.y, h, false);
                for z in bricks(&b.z, d, wrap_z) {
                    for &y in &ys {
                        for &x in &xs {
                            let id = x + w.div_ceil(8) * (y + h.div_ceil(8) * z);
                            if self.pages.contains_key(&id) {
                                changed.insert(id);
                            }
                        }
                    }
                }
            }
            for e in self.front.iter_mut().chain(&mut self.back) {
                for &id in &changed {
                    e.queue(id, self.stamp);
                }
            }
            return;
        }
        for e in self.front.iter_mut().chain(&mut self.back) {
            for (i, tile) in e.tiles.iter().enumerate() {
                if !tile.is_empty() {
                    e.dirty[i] = true;
                }
            }
        }
    }

    pub(in crate::wgpu_backend::render_core) fn update(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        _renderer: &VoxelRenderer,
        world: &wgpu::BindGroup,
        life: &Life,
        view: &CoreView,
        p: &Pipes,
        requested: &Frame,
        look: CoreLook,
        top: i32,
    ) -> Result<(Frame, wgpu::Texture, Counts)> {
        let dims = life.world_size;
        let filtered = matches!(look.sun, SunPath::Cached { filtered: true, .. });
        let side = look
            .shadow_tile_texels
            .clamp(16, MAP / 2)
            .next_power_of_two();
        if self.settings != Some((top, filtered, side)) {
            self.front = None;
            self.back = None;
            self.settings = Some((top, filtered, side));
        }
        // The feed places cell transitions inside a stand-wide fade window. Sample those
        // pages at the existing cell grow duration, also repaint once when they finish.
        if filtered
            && !self.fades.is_empty()
            && let Some(ld) = &life.life_draw
        {
            let step = (f64::from(ld.clock) * f64::from(look.shadow_growth_steps.max(1))
                / f64::from(ld.grow_s.max(f32::EPSILON)))
            .floor() as i64;
            if self.fade_step != Some(step) {
                self.fade_step = Some(step);
                self.fades.step(ld.clock, |id| {
                    if self.pages.contains_key(&id) {
                        for e in self.front.iter_mut().chain(&mut self.back) {
                            e.queue(id, self.stamp);
                        }
                    }
                });
            }
        }
        let desired = requested.window.unwrap();
        let share = life.wrap_z && look.shadow_swap_painted && look.shadow_hold_tiles;
        if self.front.is_none() {
            self.front = Some(Epoch::new(gpu, requested.clone(), side, dims, share, None)?);
        }
        let front = self.front.as_mut().unwrap();
        // A projection under way is kept only while it is nearer the present sun than the
        // one shown: a sun turned back abandons it, and whatever is swapped in is nearer.
        let shown = front.drift(&desired, dims.1);
        if self.back.as_ref().is_some_and(|b| b.drift(&desired, dims.1) >= shown) {
            self.back = None;
        }
        let started = self.back.is_none() && shown > look.shadow_drift_texels.max(0.);
        if started {
            self.back = Some(Epoch::new(gpu, requested.clone(), side, dims, share, Some(front))?);
        }
        let in_progress = self.back.is_some();
        let mut counts = Counts::default();
        let cap =
            (look.shadow_tiles_per_frame as usize).clamp(1, ((MAP / side).pow(2) - 1) as usize);
        let front_visible = front.visible(view, dims, life.wrap_z);
        let hold = look.shadow_hold_tiles;
        let returning: Vec<_> = front_visible.iter().enumerate()
            .map(|(i, &visible)| hold && visible && !front.last_read[i] && !front.blank[i])
            .collect();
        // Apply edits that affect held depths before those depths can be read again.
        let mut pages_left = look.shadow_index_pages_per_frame.max(1) as usize;
        if !front.edits.is_empty() && returning.contains(&true) {
            counts.indexed = front.apply_returning(dims, &self.pages, &returning);
            pages_left = pages_left.saturating_sub(counts.indexed);
        }
        let back_visible = self.back.as_ref().map(|e| e.visible(view, dims, life.wrap_z));
        // Spend the remaining page budget on the shown map first, then the new projection.
        // SUNMAP-STALE: with `shadow_swap_painted`, a projection still indexing keeps half the
        // budget and indexes before its edits, so the shown map's growth edits cannot starve it;
        // one with edits blocking its swap keeps half (at least one page) and applies them first.
        let apply_then_index = |e: &mut Epoch, share: usize| {
            let n = e.apply(dims, &self.pages, share);
            n + e.index(dims, &self.pages, share - n)
        };
        if let (Some(back), Some(visible)) = (&mut self.back, &back_visible)
            && look.shadow_swap_painted
        {
            let (remaining, blocking): (usize, Vec<_>) = if back.next_page.is_some() {
                // The reserve is fixed while indexing. Only project edits if pages remain.
                let reserve = pages_left / 2;
                let share = pages_left - apply_then_index(front, pages_left - reserve);
                let left = share - back.index(dims, &self.pages, share);
                (left, back.blocking(dims, visible).take(left).collect())
            } else {
                // Peek for the reserve, then continue the same scan up to the actual share.
                let mut edits = back.blocking(dims, visible).take(pages_left).peekable();
                let reserve = if edits.peek().is_some() { pages_left.div_ceil(2) } else { 0 };
                let share = pages_left - apply_then_index(front, pages_left - reserve);
                (share, edits.take(share).collect())
            };
            counts.indexed += pages_left - remaining;
            let n = back.apply_these(dims, &self.pages, &blocking);
            counts.indexed += n + back.apply(dims, &self.pages, remaining - n);
        } else {
            let n = apply_then_index(front, pages_left);
            counts.indexed += n;
            if let Some(back) = &mut self.back {
                counts.indexed += apply_then_index(back, pages_left - n);
            }
        }
        // Ready projections have indexed all pages and applied all queued edits.
        let indexed = |e: &Epoch| e.next_page.is_none();
        let ready = |e: &Epoch| indexed(e) && e.edits.is_empty();
        let hold_back = look.shadow_swap_painted && hold;
        // Once the scan passes all possible casters for a row, its first
        // paints can share the tile budget with the shown map. Leave later
        // edits to the existing queue. No replacement can swap mid-scan.
        let early = self.back.as_ref().zip(back_visible.as_ref()).and_then(|(e, visible)| {
            let next = e.next_page.filter(|_| hold_back)?;
            let mut first = visible.clone();
            mask_unindexed_rows(&e.frame, e.range.b, e.side, dims, next, &mut first);
            for (v, stamp) in first.iter_mut().zip(&e.painted) {
                *v &= stamp.is_none();
            }
            Some(first)
        });
        // The new projection keeps up to half the tiles while it has visible work.
        let painting = early.as_ref().or(back_visible.as_ref());
        let back_owed = match (&self.back, painting) {
            (Some(e), Some(v)) if indexed(e) || hold_back => e.owed(v),
            _ => 0,
        };
        let mut budget = cap;
        // Edits queued from here until the next frame's paint are later than this paint.
        self.stamp += 1;
        let stamp = self.stamp;
        if let Some(e) = self.front.as_mut().filter(|e| indexed(e)) {
            let before = counts.tiles;
            p.paint(gpu, enc, e, &mut self.front_jobs, &self.pages, life, self.records.as_ref(), world,
                &front_visible, Some(&returning), cap - back_owed.min(cap / 2), hold, stamp, self.excluded, top, filtered, &mut counts)?;
            budget = budget.saturating_sub(counts.tiles - before);
        }
        let mut swap = false;
        if let (Some(e), Some(visible)) = (self.back.as_mut(), painting)
            && back_owed != 0
        {
            p.paint(gpu, enc, e, &mut self.back_jobs, &self.pages, life, self.records.as_ref(), world,
                visible, None, budget, hold_back, stamp, self.excluded, top, filtered, &mut counts)?;
        }
        if let (Some(e), Some(visible)) = (&self.back, &back_visible)
            && indexed(e)
        {
            // SUNMAP-STALE: plants growing in view re-dirty tiles and queue page edits faster than
            // the shared budget repays them, so "owes nothing" may never come. Painted once, a
            // tile is as current as the shown map's tiles are; what it still owes carries over,
            // except an edit queued before that first paint, which is applied before the swap.
            swap = if look.shadow_swap_painted {
                e.unpainted(visible) == 0 && e.blocking(dims, visible).next().is_none()
            } else {
                ready(e) && e.owed(visible) == 0
            };
        }
        if swap {
            self.front = self.back.take();
        }
        // Telemetry only: what each projection still owes after this frame's work.
        if let (Some(e), Some(v)) = (&self.back, &back_visible) {
            counts.back_owed = e.owed(v);
            counts.back_edits = e.edits.len();
            counts.back_indexed = indexed(e);
        }
        let front = self.front.as_mut().unwrap();
        let mut frame = front.frame.clone();
        let visible = if swap { back_visible.unwrap() } else { front_visible };
        let rows: Vec<_> = visible
            .chunks(front.row as usize)
            .map(|row| row.iter().any(|&x| x))
            .collect();
        let columns = (0..front.row as usize)
            .map(|x| visible[x..].iter().step_by(front.row as usize).any(|&v| v))
            .collect();
        frame.receiver_axes = Some((columns, rows));
        frame.still_plants = true;
        counts.front_owed = front.owed(&visible);
        counts.front_edits = front.edits.len();
        counts.visible = visible.iter().filter(|&&v| v).count();
        counts.drift = front.drift(&desired, dims.1);
        let shown_window = front.frame.window.unwrap();
        counts.shown_slopes = [shown_window.a, shown_window.b];
        counts.sun_slopes = [desired.a, desired.b];
        counts.texels_per_voxel = [shown_window.kx, shown_window.kz];
        self.pending = !ready(front) || self.back.is_some() || front.owed(&visible) > 0;
        front.last_read = visible;
        counts.rebuild = ShadowRebuild { started, in_progress, swapped: swap };
        if filtered {
            frame.mode = 4;
            // DUSK-SHADOWS: full weight at any sun height; the light's own strength fades it.
            frame.window.as_mut().unwrap().strength = 1.;
        }
        Ok((frame, front.map.clone(), counts))
    }
}

#[derive(Default, Debug)]
pub(crate) struct Counts {
    pub rebuild: ShadowRebuild,
    pub indexed: usize,
    pub tiles: usize,
    pub blocks: usize,
    pub clears: usize,
    /// Visible tiles of the shown map still owed a repaint, and its queued page edits.
    pub front_owed: usize,
    pub front_edits: usize,
    /// The same for the replacement under construction, and whether its indexing is done.
    pub back_owed: usize,
    pub back_edits: usize,
    pub back_indexed: bool,
    /// Visible tiles of the shown map.
    pub visible: usize,
    /// The shown projection's drift from the present sun, map texels at the world's height.
    pub drift: f32,
    /// Shadow slopes (x and z offset per unit of height) of the shown projection and the present sun.
    pub shown_slopes: [f32; 2],
    pub sun_slopes: [f32; 2],
    /// Map texels per world voxel along x and z.
    pub texels_per_voxel: [f32; 2],
}

/// Keep at most 256 KiB per pass. An unusually large repaint (e.g. returning
/// tiles outside the rolling budget) gets an exact-sized, one-use buffer.
fn upload_casters(gpu: &Gpu, slot: &mut Option<wgpu::Buffer>, bytes: &[u8]) -> Result<wgpu::Buffer> {
    const RETAIN: u64 = 256 << 10;
    let len = bytes.len() as u64;
    let buffer = if let Some(b) = slot.as_ref().filter(|b| b.size() >= len) {
        b.clone()
    } else {
        let (buffer, fault) = gpu.scoped(|| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("dirty shadow pages"),
            size: if len <= RETAIN { len.next_power_of_two() } else { len },
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        if let Some(fault) = fault { anyhow::bail!("plant caster list: {fault}"); }
        if len <= RETAIN {
            *slot = Some(buffer.clone());
        }
        buffer
    };
    gpu.queue.write_buffer(&buffer, 0, bytes);
    Ok(buffer)
}

/// Claim entries a caster draw instance covers.
const CELLS_PER_BLOCK: u32 = 32;
/// Corners of a stopping cell's sun-facing faces: the top's four and three lower ones.
const CORNERS_PER_CELL: u32 = 7;
/// Triangles a stopping cell casts: its top and the two sides turned to the sun.
pub(crate) const TRIANGLES_PER_CELL: u32 = 6;

/// The faces of [`CELLS_PER_BLOCK`] cells over their shared corners (`cachedPlant`): top
/// 0-1-2-3, the x side 1-4-5-2 and the z side 3-2-5-6.
fn caster_indices() -> Vec<u16> {
    const FACES: [u16; 18] = [0, 1, 2, 0, 2, 3, 1, 4, 5, 1, 5, 2, 3, 2, 5, 3, 5, 6];
    (0..CELLS_PER_BLOCK as u16)
        .flat_map(|c| FACES.map(|k| k + c * CORNERS_PER_CELL as u16))
        .collect()
}

#[derive(Clone)]
pub(in crate::wgpu_backend::render_core) struct Pipes {
    indices: wgpu::Buffer,
    draw: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    data: wgpu::BindGroupLayout,
}
impl Pipes {
    pub(in crate::wgpu_backend::render_core) fn new(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, wrap_z: bool) -> Result<Self> {
        let src = source()?;
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("retained plant casters"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let data = layout(
            gpu,
            "plant claim pages",
            &(0..4).map(storage_entry).collect::<Vec<_>>(),
        );
        let build = |clear| {
            let groups = [Some(world_layout), Some(&data)];
            let layout = gpu
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("plant shadow tile"),
                    bind_group_layouts: if clear { &[] } else { &groups },
                    immediate_size: if clear { 0 } else { 48 },
                });
            let blocks = [Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Sint32x4],
            })];
            crate::pipeline_cache::render_pipeline(
                &gpu.device,
                &wgpu::RenderPipelineDescriptor {
                    label: Some("plant shadow tile"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(if clear {
                            "clearShadowTile"
                        } else {
                            "cachedPlant"
                        }),
                        buffers: if clear { &[] } else { &blocks },
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &[("WRAP_Z", f64::from(wrap_z))],
                            ..Default::default()
                        },
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: MAP_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(if clear {
                            wgpu::CompareFunction::Always
                        } else {
                            wgpu::CompareFunction::Greater
                        }),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    fragment: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: gpu.disk_pipeline_cache(),
                },
            )
        };
        use wgpu::util::DeviceExt;
        let indices = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("plant caster faces"),
            contents: bytemuck::cast_slice(&caster_indices()),
            usage: wgpu::BufferUsages::INDEX,
        });
        Ok(Self {
            indices,
            draw: build(false),
            clear: build(true),
            data,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        e: &mut Epoch,
        job_buffer: &mut Option<wgpu::Buffer>,
        pages: &BTreeMap<u32, u32>,
        life: &Life,
        records: Option<&wgpu::Buffer>,
        world: &wgpu::BindGroup,
        visible: &[bool],
        returning: Option<&[bool]>,
        budget: usize,
        hold: bool,
        stamp: u64,
        excluded: u32,
        top: i32,
        filtered: bool,
        counts: &mut Counts,
    ) -> Result<()> {
        let mut clear = Vec::new();
        let mut draws = Vec::new();
        let mut blocks = Vec::<[i32; 4]>::new();
        let mut next = e.cursor;
        // Only the shown map has returning tiles. On a held replacement, panning can
        // expose unpainted tiles behind the cursor. Visit them before spending another
        // draw on a tile that already has depths, then use spare draws for repaints.
        let first_paints = hold && returning.is_none();
        let returning = returning.unwrap_or_default();
        let urgent = returning.iter().enumerate().filter_map(|(i, &returning)| returning.then_some(i));
        let regular = (0..e.tiles.len()).map(|offset| (e.cursor + offset) % e.tiles.len())
            .filter(|&i| !returning.get(i).copied().unwrap_or(false));
        let first = regular.clone().take(if first_paints { e.tiles.len() } else { 0 });
        let order = urgent.map(|i| (i, true, false))
            .chain(first.map(|i| (i, false, true)))
            .chain(regular.map(|i| (i, false, false)));
        for (i, urgent, first_only) in order {
            if hold && !urgent && draws.len() >= budget {
                break;
            }
            if !visible[i] || !e.dirty[i] || (first_only && e.painted[i].is_some()) {
                continue;
            }
            // Past the budget a held tile keeps its last depths (a removed caster lingers
            // until the repaint) rather than losing every caster's shadow at once.
            let painted = urgent || draws.len() < budget;
            if !e.blank[i] && (painted || !hold) {
                clear.push(i);
                e.blank[i] = true;
                if !painted {
                    // Cleared and not repainted: its casters are missing until its paint.
                    e.painted[i] = None;
                }
            }
            if !painted {
                continue;
            }
            let start = blocks.len() as u32;
            for &(brick, x, z) in e.tiles[i].iter() {
                // A removed page whose edit is still queued has nothing left to draw.
                let n = pages.get(&brick).copied().unwrap_or(0);
                for first in (0..n).step_by(CELLS_PER_BLOCK as usize) {
                    blocks.push([brick as i32, first as i32, x, z]);
                }
            }
            e.dirty[i] = false;
            e.painted[i].get_or_insert(stamp);
            e.blank[i] = blocks.len() == start as usize;
            draws.push((i, start..blocks.len() as u32));
            if !urgent {
                next = (i + 1) % e.tiles.len();
            }
        }
        e.cursor = next;
        counts.blocks += blocks.len();
        counts.tiles += draws.len();
        counts.clears += clear.len();
        if blocks.is_empty() && clear.is_empty() {
            return Ok(());
        }
        let bytes = bytemuck::cast_slice(&blocks);
        let jobs = if bytes.is_empty() { None } else { Some(upload_casters(gpu, job_buffer, bytes)?) };
        let scissor = |pass: &mut wgpu::RenderPass<'_>, i: usize| {
            pass.set_scissor_rect(
                i as u32 % e.row * e.side,
                i as u32 / e.row * e.side,
                e.side,
                e.side,
            )
        };
        let mut pass = depth_pass(enc, &e.view, "update plant shadow tiles", false);
        pass.set_pipeline(&self.clear);
        for i in clear {
            scissor(&mut pass, i);
            pass.draw(0..3, 0..1);
        }
        if let (Some(jobs), Some(ld), Some(records)) =
            (jobs.as_ref(), life.life_draw.as_ref(), records)
        {
            let buffers = [
                &ld.out.bins.offsets,
                &ld.out.bins.cells,
                &ld.out.cells,
                records,
            ];
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("plant shadow pages"),
                layout: &self.data,
                entries: &buffers
                    .iter()
                    .enumerate()
                    .map(|(i, b)| wgpu::BindGroupEntry {
                        binding: i as u32,
                        resource: b.as_entire_binding(),
                    })
                    .collect::<Vec<_>>(),
            });
            let w = e.frame.window.unwrap();
            let u = [
                w.a,
                w.b,
                w.x0,
                w.z0,
                2. * w.kx / MAP as f32,
                -2. * w.kz / MAP as f32,
                1. / life.world_size.1 as f32,
                ld.grow_s,
                f32::from_bits(excluded),
                f32::from_bits(top as u32),
                f32::from_bits(u32::from(filtered)),
                ld.clock,
            ];
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &group, &[]);
            pass.set_immediates(0, bytemuck::cast_slice(&u));
            pass.set_vertex_buffer(0, jobs.slice(..bytes.len() as u64));
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
            let n = CELLS_PER_BLOCK * TRIANGLES_PER_CELL * 3;
            for (i, range) in draws {
                if !range.is_empty() {
                    scissor(&mut pass, i);
                    pass.draw_indexed(0..n, 0, range);
                }
            }
        }
        Ok(())
    }
}
