//! A dense per-column stand index for the plant step's neighbour lookups on the
//! x-major `(site, place)`-sorted list, controlled by `flora.column_index`.
//!
//! - `index`: seed-bank and propagation stand lookups and newcomer canopy-light
//!   scans use the index.
//! - `settle` (default): also settle only faces touched by births and deaths after
//!   the seed bank's first full settling pass in each plant step.
//! - `off`: binary searches and slab scans, with a full settle on every bank tick.
//!
//! Built once per plant step before the seed bank, the index is repaired slab by
//! slab after births and overtoppings. Each slab (one `x`) keeps stand offsets
//! from its start, filed by `z`, so an insertion shifts only that slab's offsets.
//! Lookups return the same stands in the same order as the searches and scans.
use std::ops::Range;

use crate::{ColumnIndex, FaceLayer, FloraConfig, Site, Stand};

/// One `x`: its stands' offsets from the slab's first, ascending within each `z`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Slab {
    /// `depth + 1` starts into `ent`, by `z`.
    col: Vec<u32>,
    ent: Vec<u32>,
}

impl Slab {
    fn build(slab: &[Stand], depth: usize) -> Slab {
        let mut s = Slab { col: Vec::new(), ent: Vec::new() };
        s.rebuild(slab, depth, &mut Vec::new());
        s
    }

    /// [`Slab::build`] into this slab's own lists (PLANT-SPREAD D: no allocation once warm);
    /// `fill` is scratch.
    fn rebuild(&mut self, slab: &[Stand], depth: usize, fill: &mut Vec<u32>) {
        let col = &mut self.col;
        col.clear();
        col.resize(depth + 1, 0);
        for s in slab {
            col[s.site.z as usize + 1] += 1;
        }
        for z in 0..depth {
            col[z + 1] += col[z];
        }
        fill.clear();
        fill.extend_from_slice(col);
        let ent = &mut self.ent;
        ent.clear();
        ent.resize(slab.len(), 0);
        for (k, s) in slab.iter().enumerate() {
            let z = s.site.z as usize;
            ent[fill[z] as usize] = k as u32;
            fill[z] += 1;
        }
    }
}

/// The stands filed by column. See the module docs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StandColumns {
    width: u32,
    depth: u32,
    /// `width + 1`: the index of each slab's first stand.
    start: Vec<u32>,
    slabs: Vec<Slab>,
    /// In `settle` mode: the step's first full `settle_places` pass has run.
    pub(crate) settled: bool,
    pub(crate) settle_touched: bool,
}

impl StandColumns {
    /// The step's index when the mode asks for one.
    pub(crate) fn for_step(mode: ColumnIndex, stands: &[Stand], width: u32, depth: u32) -> Option<StandColumns> {
        if mode == ColumnIndex::Off {
            return None;
        }
        let mut c = StandColumns::build(stands, width, depth)?;
        c.settle_touched = mode == ColumnIndex::Settle;
        Some(c)
    }

    /// [`StandColumns::for_step`] reusing `scratch`'s lists when it is an index of this world
    /// (PLANT-SPREAD D: a spread step builds one every tick).
    pub(crate) fn for_step_reusing(mode: ColumnIndex, stands: &[Stand], width: u32, depth: u32, scratch: Option<StandColumns>) -> Option<StandColumns> {
        if mode == ColumnIndex::Off {
            return None;
        }
        let Some(mut c) = scratch.filter(|c| (c.width, c.depth) == (width, depth) && c.slabs.len() == width as usize) else {
            return StandColumns::for_step(mode, stands, width, depth);
        };
        let w = width as usize;
        c.start.clear();
        c.start.resize(w + 1, 0);
        for s in stands {
            if s.site.x >= width || s.site.z >= depth {
                return None;
            }
            c.start[s.site.x as usize + 1] += 1;
        }
        for x in 0..w {
            c.start[x + 1] += c.start[x];
        }
        let mut fill = Vec::new();
        for x in 0..w {
            let r = c.start[x] as usize..c.start[x + 1] as usize;
            c.slabs[x].rebuild(&stands[r], depth as usize, &mut fill);
        }
        c.settled = false;
        c.settle_touched = mode == ColumnIndex::Settle;
        Some(c)
    }

    /// The index of `stands` (sorted by `(site, place)`), or `None` if a stand lies outside
    /// `width x depth` or the world has no columns.
    pub(crate) fn build(stands: &[Stand], width: u32, depth: u32) -> Option<StandColumns> {
        if width == 0 || depth == 0 {
            return None;
        }
        let (w, d) = (width as usize, depth as usize);
        let mut start = vec![0u32; w + 1];
        for s in stands {
            if s.site.x >= width || s.site.z >= depth {
                return None;
            }
            start[s.site.x as usize + 1] += 1;
        }
        for x in 0..w {
            start[x + 1] += start[x];
        }
        let slabs = (0..w)
            .map(|x| Slab::build(&stands[start[x] as usize..start[x + 1] as usize], d))
            .collect();
        Some(StandColumns {
            width,
            depth,
            start,
            slabs,
            settled: false,
            settle_touched: false,
        })
    }

    pub(crate) fn depth(&self) -> u32 {
        self.depth
    }

    /// Slab `x`'s stands, as `stands.partition_point(x < ..)..partition_point(x <= ..)`.
    #[inline]
    pub(crate) fn slab(&self, x: u32) -> Range<usize> {
        let x = x as usize;
        self.start[x] as usize..self.start[x + 1] as usize
    }

    /// Column `(x, z)`'s stands, ascending.
    #[inline]
    pub(crate) fn column(&self, x: u32, z: u32) -> impl Iterator<Item = usize> + '_ {
        let base = self.start[x as usize] as usize;
        let s = &self.slabs[x as usize];
        s.ent[s.col[z as usize] as usize..s.col[z as usize + 1] as usize]
            .iter()
            .map(move |&k| base + k as usize)
    }

    /// The stand holding `layer` on `site`: `find_stand(..).ok()`.
    #[inline]
    pub(crate) fn find(&self, config: &FloraConfig, stands: &[Stand], site: Site, layer: FaceLayer) -> Option<usize> {
        if site.x >= self.width || site.z >= self.depth {
            return crate::find_stand(config, stands, site, layer).ok();
        }
        self.column(site.x, site.z)
            .find(|&i| config.stand_key(&stands[i]) == (site, layer))
    }

    /// Slab `x`'s stands in the rows `zs` (distinct), into `out`, ascending: the slab scan's
    /// stands in those rows, in the scan's order.
    pub(crate) fn gather(&self, x: u32, zs: &[u32], out: &mut Vec<u32>) {
        out.clear();
        let s = &self.slabs[x as usize];
        for &z in zs {
            out.extend_from_slice(&s.ent[s.col[z as usize] as usize..s.col[z as usize + 1] as usize]);
        }
        out.sort_unstable();
        let base = self.start[x as usize];
        for k in out.iter_mut() {
            *k += base;
        }
    }

    /// After births and deaths in the slabs `xs` (any order, repeats allowed): the starts of
    /// every slab and the files of the slabs in `xs`, from the changed `stands`.
    pub(crate) fn repair(&mut self, stands: &[Stand], xs: &mut Vec<u32>) {
        if xs.is_empty() {
            return;
        }
        xs.sort_unstable();
        xs.dedup();
        let w = self.width as usize;
        let mut count: Vec<u32> = (0..w).map(|x| self.start[x + 1] - self.start[x]).collect();
        for &x in xs.iter() {
            if x >= self.width {
                continue;
            }
            let a = stands.partition_point(|s| s.site.x < x);
            let b = a + stands[a..].partition_point(|s| s.site.x <= x);
            count[x as usize] = (b - a) as u32;
        }
        self.start[0] = 0;
        for x in 0..w {
            self.start[x + 1] = self.start[x] + count[x];
        }
        debug_assert_eq!(self.start[w] as usize, stands.len(), "a stand outside the index");
        let d = self.depth as usize;
        for &x in xs.iter() {
            if x >= self.width {
                continue;
            }
            let r = self.slab(x);
            let mut fill = Vec::new();
            self.slabs[x as usize].rebuild(&stands[r], d, &mut fill);
        }
    }

    /// Whether this index is the one `stands` builds (tests).
    #[cfg(test)]
    pub(crate) fn is_fresh(&self, stands: &[Stand]) -> bool {
        StandColumns::build(stands, self.width, self.depth).is_some_and(|f| f.start == self.start && f.slabs == self.slabs)
    }
}

/// `find_stand(..).ok()`, through the index when there is one.
#[inline]
pub(crate) fn find(
    cols: Option<&StandColumns>,
    config: &FloraConfig,
    stands: &[Stand],
    site: Site,
    layer: FaceLayer,
) -> Option<usize> {
    match cols {
        Some(c) => c.find(config, stands, site, layer),
        None => crate::find_stand(config, stands, site, layer).ok(),
    }
}

#[cfg(test)]
mod tests {
    //! The index finds what the binary searches and slab scans find: the same stand on a
    //! face, the same shaders in the same order (so `canopy_light` to the bit), and after a
    //! repair the index a fresh build gives. The touched-only settle leaves the list the full
    //! pass leaves. Random stands on a small world, both topologies; no tuned number.
    use super::*;
    use crate::step::{canopy_light, canopy_light_with, settle_places, settle_places_at};
    use crate::{FloraLedger, Species, Trophic};
    use cubarium_voxel::{Config as VoxelConfig, Topology, World};

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn unit(&mut self) -> f64 {
            self.next() as f64 / (1u64 << 31) as f64
        }
    }

    // Deeper than the widest shade window (2 * reach + 1), so the row gather is exercised.
    const W: u32 = 40;
    const D: u32 = 48;

    fn world(topology: Topology) -> World {
        World::empty(VoxelConfig {
            width: W,
            height: 10,
            depth: D,
            voxel_m: 0.125,
            topology,
            ..VoxelConfig::default()
        })
    }

    fn photo(config: &FloraConfig) -> Vec<Species> {
        Species::ALL.iter().copied().filter(|&s| config.species(s).trophic == Trophic::Photo).collect()
    }

    fn stand(config: &FloraConfig, rng: &mut Lcg, site: Site, species: Species, place: FaceLayer) -> Stand {
        let mut s = crate::seeds::newborn_stand(config, site, species);
        let sc = config.species(species);
        s.wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min).max(0.0);
        s.foliage = s.wood * rng.unit();
        s.place = place;
        s
    }

    /// Stands on ~60 % of the columns, at random heights, a third of the faces with a plant
    /// beneath and some with a fungus; sorted as the layer keeps them.
    fn stands(config: &FloraConfig, rng: &mut Lcg) -> Vec<Stand> {
        let plants = photo(config);
        let fungi: Vec<Species> = Species::ALL.iter().copied().filter(|&s| config.species(s).trophic != Trophic::Photo).collect();
        let mut out = Vec::new();
        for x in 0..W {
            for z in 0..D {
                if rng.below(10) >= 6 {
                    continue;
                }
                let site = Site { x, y: 1 + rng.below(6) as u32, z };
                let sp = plants[rng.below(plants.len() as u64) as usize];
                out.push(stand(config, rng, site, sp, FaceLayer::Plant));
                if rng.below(3) == 0 {
                    let sp = plants[rng.below(plants.len() as u64) as usize];
                    out.push(stand(config, rng, site, sp, FaceLayer::Under));
                }
                if !fungi.is_empty() && rng.below(5) == 0 {
                    let sp = fungi[rng.below(fungi.len() as u64) as usize];
                    out.push(stand(config, rng, site, sp, FaceLayer::Fungus));
                }
            }
        }
        out.sort_by_key(|s| config.stand_key(s));
        out
    }

    fn random_site(rng: &mut Lcg, stands: &[Stand]) -> Site {
        // Half on a held face, half anywhere (mostly empty, sometimes another height).
        if rng.below(2) == 0 {
            stands[rng.below(stands.len() as u64) as usize].site
        } else {
            Site { x: rng.below(W as u64) as u32, y: 1 + rng.below(6) as u32, z: rng.below(D as u64) as u32 }
        }
    }

    fn assert_finds(config: &FloraConfig, cols: &StandColumns, stands: &[Stand], rng: &mut Lcg) {
        for _ in 0..2000 {
            let site = random_site(rng, stands);
            for layer in [FaceLayer::Plant, FaceLayer::Under, FaceLayer::Fungus] {
                assert_eq!(
                    cols.find(config, stands, site, layer),
                    crate::find_stand(config, stands, site, layer).ok(),
                    "{site:?} {layer:?}"
                );
            }
            let x = site.x;
            let a = stands.partition_point(|s| s.site.x < x);
            let b = a + stands[a..].partition_point(|s| s.site.x <= x);
            assert_eq!(cols.slab(x), a..b);
            let col: Vec<usize> = (a..b).filter(|&i| stands[i].site.z == site.z).collect();
            assert_eq!(cols.column(x, site.z).collect::<Vec<_>>(), col);
        }
    }

    #[test]
    fn the_index_finds_what_the_searches_and_scans_find() {
        for topology in [Topology::Ring, Topology::Torus] {
            let w = world(topology);
            let view = w.view();
            let config = FloraConfig::for_voxel_size(0.125);
            let mut rng = Lcg(7);
            let mut list = stands(&config, &mut rng);
            let mut cols = StandColumns::build(&list, W, D).expect("in range");
            assert_finds(&config, &cols, &list, &mut rng);

            // A newcomer's light, through the index and through the scan, to the bit; at the
            // walls and the seam as well as inside. The window must be narrower than the
            // world's depth, or the index reads whole slabs and the row gather goes untested.
            let reach = crate::step::shade_reach(&config, 0.125);
            assert!(2 * reach + 1 < i64::from(D), "reach {reach}");
            let plants = photo(&config);
            let mut shaded = 0;
            for k in 0..400 {
                let mut site = random_site(&mut rng, &list);
                if k % 4 == 0 {
                    site.z = [0, 1, D - 2, D - 1][k / 4 % 4];
                }
                let sp = plants[rng.below(plants.len() as u64) as usize];
                let nb = crate::seeds::newborn_stand(&config, site, sp);
                let open = 0.5 + 0.5 * rng.unit();
                let scan = canopy_light(&config, &list, &view, open, &nb);
                let indexed = canopy_light_with(&config, &list, &view, open, &nb, Some(&cols));
                assert_eq!(scan.to_bits(), indexed.to_bits(), "{site:?} {sp:?}");
                shaded += usize::from(scan < 0.999 * crate::step::light_response(config.species(sp), open));
            }
            assert!(shaded > 0, "no receiver was shaded: the comparison read nothing");

            // Births and deaths in a few slabs, then a repair: the index a fresh build gives.
            for _ in 0..5 {
                let mut xs = Vec::new();
                for _ in 0..6 {
                    let i = rng.below(list.len() as u64) as usize;
                    xs.push(list.remove(i).site.x);
                }
                let mut born = Vec::new();
                for _ in 0..6 {
                    let site = Site { x: rng.below(W as u64) as u32, y: 7 + rng.below(2) as u32, z: rng.below(D as u64) as u32 };
                    if crate::find_stand(&config, &list, site, FaceLayer::Plant).is_err() && !born.iter().any(|b: &Stand| b.site == site) {
                        born.push(stand(&config, &mut rng, site, plants[0], FaceLayer::Plant));
                        xs.push(site.x);
                    }
                }
                crate::step::insert_sorted(&config, &mut list, born);
                cols.repair(&list, &mut xs);
                assert!(cols.is_fresh(&list));
                assert_finds(&config, &cols, &list, &mut rng);
            }
        }
    }

    #[test]
    fn settling_the_touched_faces_leaves_what_the_full_pass_leaves() {
        let config = FloraConfig::for_voxel_size(0.125);
        let plants = photo(&config);
        let mut rng = Lcg(11);
        for _ in 0..20 {
            let mut list = stands(&config, &mut rng);
            let mut ledger = FloraLedger::default();
            settle_places(&config, &mut list, &mut ledger);
            // Touch some faces: a plant beneath that may outgrow the top one, a top plant
            // gone with its beneath left, a new top plant.
            let mut touched = Vec::new();
            for _ in 0..30 {
                let i = rng.below(list.len() as u64) as usize;
                let site = list[i].site;
                let run = crate::on_site(&list, site);
                match rng.below(3) {
                    0 if !list[run.clone()].iter().any(|s| s.place == FaceLayer::Under) => {
                        let sp = plants[rng.below(plants.len() as u64) as usize];
                        let mut s = stand(&config, &mut rng, site, sp, FaceLayer::Under);
                        s.wood = config.species(s.species).wood_max;
                        crate::step::insert_sorted(&config, &mut list, vec![s]);
                    }
                    1 => {
                        if let Some(p) = run.clone().find(|&k| list[k].place == FaceLayer::Plant) {
                            list.remove(p);
                        }
                    }
                    _ => continue,
                }
                touched.push(site);
            }
            assert!(!touched.is_empty());
            let (mut full, mut at) = (list.clone(), list);
            let (mut l_full, mut l_at) = (FloraLedger::default(), FloraLedger::default());
            settle_places(&config, &mut full, &mut l_full);
            settle_places_at(&config, &mut at, &mut l_at, &touched, &mut None);
            assert_eq!(full, at);
            assert_eq!(l_full.escapes, l_at.escapes);
        }
    }
}
