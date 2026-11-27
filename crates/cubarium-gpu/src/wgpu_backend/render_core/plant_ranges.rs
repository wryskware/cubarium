//! Presenter-side reservations and reverse brick membership. Capacity includes cells
//! thinned or clipped by the shader. The GPU alone decides which fade orphans still show.
use super::*;
use std::collections::BTreeSet;

type Footprint = BTreeMap<u32, u32>;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Range {
    pub start: u32,
    pub capacity: u32,
}

impl Range {
    fn reserve(&mut self, heap: &mut Spans, n: u32) {
        if n == self.capacity || (n != 0 && n < self.capacity) {
            return;
        }
        if self.capacity != 0 {
            heap.release(self.start, self.capacity);
        }
        self.start = if n == 0 { 0 } else { heap.alloc(n) };
        self.capacity = n;
    }
}

#[derive(Default)]
struct Stand {
    range: Range,
    footprint: Footprint,
    orphan_pages: Footprint,
}

#[derive(Default)]
pub(super) struct Page {
    pub range: Range,
    pub stands: BTreeSet<u32>,
    bound: u32,
}

#[derive(Default)]
pub(super) struct PlantRanges {
    stands: HashMap<u32, Stand>,
    pub pages: BTreeMap<u32, Page>,
    pub cells: Spans,
    pub bins: Spans,
}

impl ShapeLib {
    fn model(&self, id: u32) -> &[[u32; 4]] {
        self.heads.get(id as usize).map_or(&[], |h| &self.cells[h[0] as usize..(h[0] + h[1]) as usize])
    }

    fn footprint(&self, r: &GpuInstance, id: u32, dims: (u32,u32,u32), wrap: bool) -> Footprint {
        let (w,h,d) = dims;
        let mut pages = Footprint::new();
        for c in self.model(id) {
            let [dx,dy,dz] = unpack(c[0]);
            let (x,z) = match r.bits & 3 {
                0 => (dx,dz), 1 => (dz,-dx), 2 => (-dx,-dz), _ => (-dz,dx),
            };
            let y = ((r.anchor >> 12) & 1023) as i32 + dy;
            let z = (r.anchor >> 22) as i32 + z;
            if !(0..h as i32).contains(&y) || (!wrap && !(0..d as i32).contains(&z)) {
                continue;
            }
            let x = ((r.anchor & 4095) as i32 + x).rem_euclid(w as i32) as u32;
            let z = z.rem_euclid(d as i32) as u32;
            *pages.entry(crate::voxel::brick_of(w,h,x,y as u32,z)).or_default() += 1;
        }
        pages
    }

    // Only a crossing of a cell's 24-bit thinning threshold changes the effective fill.
    fn same_fill(&self, id: u32, stand: u64, a: &[u32;4], b: &[u32;4]) -> bool {
        a == b || self.model(id).iter().all(|c| {
            let tag = c[1] & 255;
            let layer = (tag & 15) as usize;
            if !matches!(tag >> 4, 1 | 2) || layer >= 4 || a[layer] == b[layer] {
                return true;
            }
            let [x,y,z] = unpack(c[0]);
            let key = (x as u16 as u64) | ((y as u16 as u64) << 16)
                | ((z as u16 as u64) << 32) | ((layer as u64) << 48);
            let threshold = (mix(mix(stand) ^ key) >> 40) as u32;
            (threshold < a[layer]) == (threshold < b[layer])
        })
    }
}

fn unpack(w: u32) -> [i32;3] {
    [(w << 22) as i32 >> 22, (w << 10) as i32 >> 20, w as i32 >> 22]
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

impl PlantRanges {
    pub fn touch(&self, slot: u32, pages: &mut BTreeSet<u32>) {
        if let Some(stand) = self.stands.get(&slot) { pages.extend(stand.footprint.keys().copied()); }
    }

    pub fn range(&self, s: u32) -> Range {
        self.stands.get(&s).map_or(Range::default(), |s| s.range)
    }

    pub fn update(&mut self, lib: &ShapeLib, old: GpuInstance, r: GpuInstance,
        dims: (u32,u32,u32), wrap: bool, capture: bool, captured: bool, bound: u32,
        dirty: &mut BTreeSet<u32>) {
        let mut stand = self.stands.remove(&r.slot).unwrap_or_default();
        for (&b,&n) in &stand.footprint {
            let page = self.pages.get_mut(&b).expect("resident page");
            page.stands.remove(&r.slot);
            page.bound -= n;
            dirty.insert(b);
        }
        stand.footprint.clear();
        if !captured {
            stand.orphan_pages.clear();
        } else if capture && !settled(&old) && old.bits & BIT_LEAVING == 0 {
            for (b,n) in lib.footprint(&old, old.prev_shape, dims, wrap) {
                *stand.orphan_pages.entry(b).or_default() += n;
            }
        }
        stand.range.reserve(&mut self.cells, bound);
        if r.alive() {
            stand.footprint.clone_from(&stand.orphan_pages);
            let mut shapes = Vec::with_capacity(2);
            if r.bits & BIT_LEAVING == 0 { shapes.push(r.shape); }
            if r.bits & BIT_LEAVING != 0 || (!settled(&r) && r.prev_shape != r.shape) {
                shapes.push(r.prev_shape);
            }
            for id in shapes {
                for (b,n) in lib.footprint(&r, id, dims, wrap) {
                    *stand.footprint.entry(b).or_default() += n;
                }
            }
            for (&b,&n) in &stand.footprint {
                let p = self.pages.entry(b).or_default();
                p.stands.insert(r.slot);
                p.bound += n;
                dirty.insert(b);
            }
            self.stands.insert(r.slot, stand);
        }
    }

    pub fn reserve_pages(&mut self, dirty: &BTreeSet<u32>) {
        for b in dirty {
            let Some(p) = self.pages.get_mut(b) else { continue };
            p.range.reserve(&mut self.bins, p.bound);
            if p.stands.is_empty() {
                self.pages.remove(b);
            }
        }
    }
}

pub(super) fn geometry(lib: &ShapeLib, a: &GpuInstance, b: &GpuInstance, captured: bool) -> bool {
    let identity = |r: &GpuInstance| (r.id, r.anchor, r.shape, r.prev_shape,
        r.bits & (BIT_ALIVE | BIT_QUARTER | BIT_LEAVING | BIT_RETURN));
    if identity(a) != identity(b) { return true; }
    if !lib.same_fill(b.shape,b.stand_id(),&a.fill,&b.fill)
        || !lib.same_fill(b.prev_shape,b.stand_id(),&a.prev_fill,&b.prev_fill) { return true; }
    // Colour-only fades with the same kept cell on each side have no cell motion.
    let moving = |r: &GpuInstance| !settled(r) &&
        (r.bits & (BIT_RETURN | BIT_LEAVING) != 0 || r.shape != r.prev_shape
        || !lib.same_fill(r.shape,r.stand_id(),&r.fill,&r.prev_fill));
    moving(a) != moving(b) || ((moving(a) || captured) && (a.t0 != b.t0 || settled(a) != settled(b)))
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
