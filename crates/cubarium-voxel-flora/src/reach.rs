//! Crowns live in reusable slots. A footprint stores only its slot number, ordered by
//! (site, place). Moving a dense stand therefore never changes its column memberships.
//! Each x slab orders its live slots. A Fenwick tree of slab lengths translates between
//! slab offsets and dense ranks without updating the starts of all subsequent slabs.
use crate::{Crown, FaceLayer, FloraConfig, Site, Stand, crown_columns};
use cubarium_voxel::Wrap;

// Growing the arena must not copy a world's worth of crown geometry. The slot
// addresses a page and an offset, and released slots are reused before growing.
const PAGE: usize = 128;

#[derive(Clone, Debug, Default)]
struct CrownPages(Vec<Vec<Crown>>);

impl CrownPages {
    fn put(&mut self, slot: u32, crown: Crown) {
        let i = slot as usize;
        if i / PAGE == self.0.len() {
            self.0.push(Vec::with_capacity(PAGE));
        }
        let page = &mut self.0[i / PAGE];
        if i % PAGE == page.len() {
            page.push(crown);
        } else {
            page[i % PAGE] = crown;
        }
    }
}

impl std::ops::Index<u32> for CrownPages {
    type Output = Crown;

    fn index(&self, slot: u32) -> &Crown {
        let i = slot as usize;
        &self.0[i / PAGE][i % PAGE]
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Reach {
    crowns: CrownPages,
    positions: Vec<(u32, u32)>,
    free: Vec<u32>,
    slabs: Vec<Vec<u32>>,
    counts: Vec<u32>,
    columns: Vec<Vec<u32>>,
}

impl Reach {
    pub fn len(&self) -> usize {
        self.positions.len() - self.free.len()
    }

    /// Test plumbing (REACH-INDEX-TESTS): whether every live crown sits in the slot of its
    /// dense rank, as a whole build leaves it.
    pub fn slots_dense(&self) -> bool {
        self.slabs.iter().flatten().enumerate().all(|(i, &slot)| slot as usize == i)
    }

    // A worldless cache has a single slab. Clamping also keeps out-of-world fixtures
    // in their actual dense order at the end of the last slab.
    fn slab(&self, x: u32) -> usize {
        (x as usize).min(self.slabs.len() - 1)
    }

    fn base(&self, mut x: usize) -> u32 {
        let mut sum = 0;
        while x != 0 {
            sum += self.counts[x];
            x &= x - 1;
        }
        sum
    }

    fn resize_slab(&mut self, x: usize, grow: bool) {
        let mut k = x + 1;
        while k < self.counts.len() {
            if grow {
                self.counts[k] += 1
            } else {
                self.counts[k] -= 1
            }
            k += k & k.wrapping_neg();
        }
    }

    /// Slot at an old dense rank, used to identify the removals of an incoming splice.
    fn at(&self, mut rank: u32) -> u32 {
        let mut x = 0;
        let mut bit = self.slabs.len().next_power_of_two();
        while bit != 0 {
            let k = x + bit;
            if k < self.counts.len() && self.counts[k] <= rank {
                x = k;
                rank -= self.counts[k];
            }
            bit >>= 1;
        }
        self.slabs[x][rank as usize]
    }

    pub fn crown(&self, dense: usize, x: u32) -> Option<&Crown> {
        if self.slabs.is_empty() {
            return None;
        }
        let x = self.slab(x);
        let offset = dense.checked_sub(self.base(x) as usize)?;
        self.slabs[x].get(offset).map(|&slot| &self.crowns[slot])
    }

    pub fn column(&self, col: Option<usize>) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.dense_ranks(col.map_or(&[], |i| self.column_slots(i)))
    }

    /// Stable slots may be deduplicated across columns before resolving their ranks.
    /// One past the highest slot any column lists (PAR-START: a dense bitset's size).
    pub(super) fn slot_space(&self) -> usize {
        self.positions.len()
    }

    pub(super) fn column_slots(&self, col: usize) -> &[u32] {
        &self.columns[col]
    }

    pub(super) fn dense_ranks<'a>(&'a self, slots: &'a [u32]) -> impl ExactSizeIterator<Item = u32> + 'a {
        let (mut last_x, mut base) = (u32::MAX, 0);
        slots.iter().map(move |&slot| {
            let (x, offset) = self.positions[slot as usize];
            if last_x != x {
                last_x = x;
                base = self.base(x as usize);
            }
            base + offset
        })
    }

    fn key(&self, slot: u32) -> (Site, FaceLayer) {
        let crown = &self.crowns[slot];
        (crown.site, crown.place)
    }

    pub fn build(config: &FloraConfig, stands: &[Stand], wrap: Option<Wrap>) -> Self {
        let width = wrap.map_or(1, |w| w.width.max(1)) as usize;
        let mut r = Self {
            slabs: vec![Vec::new(); width],
            counts: vec![0; width + 1],
            columns: vec![Vec::new(); wrap.map_or(0, |w| w.width as usize * w.depth as usize)],
            ..Self::default()
        };
        let mut entries = 0;
        for (i, stand) in stands.iter().enumerate() {
            let slot = i as u32;
            let x = r.slab(stand.site.x);
            let crown = Crown::of(config, stand, config.voxel_m);
            r.positions.push((x as u32, r.slabs[x].len() as u32));
            r.slabs[x].push(slot);
            r.resize_slab(x, true);
            if let Some(w) = wrap {
                crown_columns(&crown, w, &mut |c| {
                    r.columns[c].push(slot);
                    entries += 1;
                });
            }
            r.crowns.put(slot, crown);
        }
        crate::spread::work(|w| {
            w.reach_builds += u64::from(wrap.is_some());
            w.reach_build_entries += entries;
        });
        r
    }

    fn footprint(&mut self, slot: u32, wrap: Option<Wrap>, insert: bool) -> u64 {
        let Some(wrap) = wrap else { return 0 };
        let crowns = &self.crowns;
        let crown = &crowns[slot];
        let key = (crown.site, crown.place);
        let mut writes = 0;
        crown_columns(crown, wrap, &mut |c| {
            let list = &mut self.columns[c];
            let pos = list.binary_search_by_key(&key, |&s| {
                let other = &crowns[s];
                (other.site, other.place)
            });
            if insert {
                let i = pos.expect_err("new footprint");
                writes += (list.len() - i + 1) as u64;
                list.insert(i, slot);
            } else {
                let i = pos.expect("old footprint");
                writes += (list.len() - i - 1) as u64;
                list.remove(i);
            }
        });
        writes
    }

    /// Only handles after an insertion or deletion in its own slab have moved.
    fn offsets(&mut self, x: usize, from: usize) {
        let shifted = &self.slabs[x][from..];
        crate::spread::work(|w| w.reach_slot_offsets += shifted.len() as u64);
        for (i, &slot) in shifted.iter().enumerate() {
            self.positions[slot as usize] = (x as u32, (from + i) as u32);
        }
    }

    /// Merge one splice's old and new occupants by their actual face place. A growth
    /// that stays in the same box writes one crown and zero footprint entries.
    pub fn replace(
        &mut self,
        config: &FloraConfig,
        at: u32,
        old_len: u32,
        new: &[Stand],
        wrap: Option<Wrap>,
    ) {
        let mut old = old_len;
        let mut rank = at;
        let mut new = new.iter().peekable();
        let (mut writes, mut crowns) = (0, 0);
        while old != 0 || new.peek().is_some() {
            let slot = (old != 0).then(|| self.at(rank));
            let left = slot.map(|s| self.key(s));
            let right = new.peek().map(|s| config.stand_key(s));
            if left.is_some() && (right.is_none() || left < right) {
                let slot = slot.unwrap();
                writes += self.footprint(slot, wrap, false);
                let (x, i) = self.positions[slot as usize];
                self.slabs[x as usize].remove(i as usize);
                self.offsets(x as usize, i as usize);
                self.resize_slab(x as usize, false);
                self.free.push(slot);
                old -= 1;
                continue;
            }
            let stand = new.next().unwrap();
            if left == right {
                let slot = slot.unwrap();
                let c = &self.crowns[slot];
                if !c.matches(stand) || c.voxel_bits != config.voxel_m.to_bits() {
                    let next = Crown::of(config, stand, config.voxel_m);
                    let changed = next.max_disc_span != c.max_disc_span;
                    if changed {
                        writes += self.footprint(slot, wrap, false);
                    }
                    self.crowns.put(slot, next);
                    if changed {
                        writes += self.footprint(slot, wrap, true);
                    }
                    crowns += 1;
                }
                old -= 1;
            } else {
                let x = self.slab(stand.site.x);
                let offset = (rank - self.base(x)) as usize;
                let c = Crown::of(config, stand, config.voxel_m);
                let slot = self.free.pop().unwrap_or_else(|| {
                    let slot = self.positions.len() as u32;
                    self.positions.push((0, 0));
                    slot
                });
                self.crowns.put(slot, c);
                self.slabs[x].insert(offset, slot);
                self.offsets(x, offset);
                self.resize_slab(x, true);
                writes += self.footprint(slot, wrap, true);
                crowns += 1;
            }
            rank += 1;
        }
        crate::spread::work(|w| {
            w.reach_patch_entries += writes;
            w.crowns_moved += crowns;
        });
    }

    /// Commands and whole-layer steps have no splice log. Skip the matching ends before
    /// merging the middle so even these refreshes leave untouched footprints in place.
    pub fn refresh(&mut self, config: &FloraConfig, stands: &[Stand], wrap: Option<Wrap>) {
        let slots = self.slabs.iter().flatten();
        let same = |(&slot, s): (&u32, &Stand)| {
            let c = &self.crowns[slot];
            c.place == s.place && c.matches(s) && c.voxel_bits == config.voxel_m.to_bits()
        };
        let prefix = slots.clone().zip(stands).take_while(|p| same(*p)).count();
        let old = self.len();
        let tail = slots
            .rev()
            .zip(stands.iter().rev())
            .take(old.min(stands.len()) - prefix)
            .take_while(|p| same(*p))
            .count();
        self.replace(
            config,
            prefix as u32,
            (old - prefix - tail) as u32,
            &stands[prefix..stands.len() - tail],
            wrap,
        );
    }
}

impl cubarium_voxel::memory::HeapBytes for Reach {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        let name = child(p, "crowns");
        r.vec(&name, &self.crowns.0);
        for page in &self.crowns.0 {
            r.vec(&name, page);
        }
        r.vec(&child(p, "positions"), &self.positions);
        self.free.heap_bytes(r, &child(p, "free"));
        self.counts.heap_bytes(r, &child(p, "counts"));
        self.slabs.heap_bytes(r, &child(p, "slabs"));
        self.columns.heap_bytes(r, &child(p, "columns"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Flora, Species, take_spread_work};

    #[test]
    fn inserting_before_a_shared_faces_two_stands_only_writes_that_column() {
        let mut flora = Flora::new(FloraConfig::default());
        let species = Species::Glowcap;
        for stage in &mut flora.config.species_mut(species).profile {
            for layer in &mut stage.layers {
                layer.radius = 0.0;
            }
        }
        let shared = Site { x: 0, y: 1, z: 0 };
        let stand = |site, place| flora.founder_stand(site, species, 1.0, place);
        let wrap = Wrap {
            width: 191,
            depth: 1,
            wrap_z: false,
        };
        let mut stands = vec![
            stand(shared, FaceLayer::Fungus),
            stand(shared, FaceLayer::Under),
        ];
        for x in 1..wrap.width {
            stands.push(stand(Site { x, ..shared }, FaceLayer::Plant));
        }
        let mut reach = Reach::build(&flora.config, &stands, Some(wrap));
        let front = stand(shared, FaceLayer::Plant);
        take_spread_work();
        reach.replace(&flora.config, 0, 0, &[front], Some(wrap));
        let work = take_spread_work();
        assert_eq!(work.reach_patch_entries, 3); // Insert and shift the two old entries.
        assert_eq!(work.crowns_moved, 1);
        assert!(reach.column(Some(0)).eq([0, 1, 2]));
        for x in 1..wrap.width {
            assert!(reach.column(Some(x as usize)).eq([x + 2]));
        }

        // Recycle the middle slot at the other end, behind every surviving stand.
        reach.replace(&flora.config, 1, 1, &[], Some(wrap));
        let last = stand(
            Site {
                x: wrap.width - 1,
                ..shared
            },
            FaceLayer::Under,
        );
        reach.replace(&flora.config, stands.len() as u32, 0, &[last], Some(wrap));
        assert!(reach.column(Some(0)).eq([0, 1]));
        assert!(
            reach
                .column(Some(wrap.width as usize - 1))
                .eq([wrap.width, wrap.width + 1])
        );
    }
}
