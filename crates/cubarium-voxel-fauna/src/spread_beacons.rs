//! The spread clock's cell index holds storage slots. Stand positions in the plant list,
//! bloom membership and live ranks can all change independently of those slots.
use super::{Beacon, BeaconList, Beacons, Source};
use crate::grid_rows::Rows;
use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{Face, FaceLayer, FloraView, Site, SpurPhase, Stand, TouchedSince};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum BeaconOrder {
    Stand(Site, FaceLayer),
    Troop(u32),
    Bloom(u32), // first slot in flower, including drained members
}

impl BeaconOrder {
    fn stand(s: &Stand) -> Self {
        Self::Stand(s.site, s.place)
    }

    fn slab(self, width: u32) -> u32 {
        match self {
            Self::Stand(site, _) => site.x.min(width - 1),
            Self::Troop(_) => width,
            Self::Bloom(slot) => width + 1 + slot / 128,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Flower {
    name: Face,
    face: Face,
    nectar: u64,
}

#[derive(Clone, Debug)]
pub(super) struct SpreadBeacons {
    width: u32,
    slots: FxHashMap<BeaconOrder, u32>,
    stands: BTreeSet<BeaconOrder>,
    troops: Vec<(u32, Site)>,
    lights: u64,
    live: Rows<(BeaconOrder, u32)>,
    flowers: FxHashMap<u32, Flower>,
    groups: FxHashMap<Face, BTreeSet<u32>>,
    bloom_keys: FxHashMap<Face, BeaconOrder>,
    spare_members: FxHashMap<u32, Vec<u32>>,
    packed: OnceLock<BeaconList>,
}

impl SpreadBeacons {
    pub fn build(b: &mut Beacons, fv: &FloraView<'_>) -> Self {
        let width = b.grid_dims.unwrap().0.max(1);
        let mut s = Self {
            width,
            live: Rows::new(width as usize + fv.cover.face_count() / 128 + 2),
            slots: Default::default(),
            stands: Default::default(),
            troops: Self::lit_troops(fv),
            lights: fv.troop_lights_revision(),
            flowers: Default::default(),
            groups: Default::default(),
            bloom_keys: Default::default(),
            spare_members: Default::default(),
            packed: OnceLock::new(),
        };
        for (slot, _) in fv.cover.flower_phase_in_slots() {
            s.set_flower(slot as u32, Self::flower(fv, slot as u32));
        }
        let grid = b.grid.as_mut().unwrap();
        for (i, source) in b.sources.iter().enumerate() {
            let key = match *source {
                Source::Stand { at, .. } => {
                    let key = BeaconOrder::stand(&fv.stands[at as usize]);
                    s.stands.insert(key);
                    key
                }
                Source::Troop { net } => BeaconOrder::Troop(net),
                Source::Bloom { first, .. } => {
                    let (slot, face) = b.members[first as usize];
                    let key = BeaconOrder::Bloom(slot);
                    s.bloom_keys.insert(fv.cover.bloom_of(face), key);
                    key
                }
                Source::Fixed => unreachable!("a plant build has only plant sources"),
            };
            s.slots.insert(key, i as u32);
            s.live.push(key.slab(width), (key, i as u32));
            grid.order.push(key);
        }
        s
    }

    pub fn rank(&self, key: BeaconOrder) -> usize {
        self.live.rank(key.slab(self.width), |&(k, _)| k < key)
    }

    pub fn slot(&self, rank: usize) -> usize {
        self.live[rank].1 as usize
    }

    pub fn packed<'a>(&'a self, b: &Beacons) -> &'a BeaconList {
        self.packed.get_or_init(|| {
            let (list, scent) =
                self.live.iter().map(|&(_, i)| (b.built[i as usize], b.built_scent[i as usize])).unzip();
            BeaconList { list, scent }
        })
    }

    fn edit_live(&mut self, key: BeaconOrder, had: bool, new: Option<u32>) {
        self.live.ensure_width(key.slab(self.width) as usize + 1);
        let at = self.rank(key);
        let width = self.width;
        let row = [(key, new.unwrap_or(0))];
        let _moved = self.live.replace(at, usize::from(had), &row[..usize::from(new.is_some())], |r| r.0.slab(width));
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconEntriesKept, _moved as u64);
    }

    fn insert(&mut self, b: &mut Beacons, key: BeaconOrder, entry: (Beacon, f64, Source), dirty: &mut Vec<usize>) {
        let i = b.built.len() as u32;
        self.slots.insert(key, i);
        if matches!(key, BeaconOrder::Stand(..)) {
            self.stands.insert(key);
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconStandsChanged, 1);
        }
        self.edit_live(key, false, Some(i));
        b.built.push(entry.0);
        b.built_scent.push(entry.1);
        b.sources.push(entry.2);
        b.live.push(0);
        let grid = b.grid.as_mut().unwrap();
        grid.order.push(key);
        grid.file(&entry.0, i, dirty);
    }

    fn remove(&mut self, b: &mut Beacons, key: BeaconOrder, dirty: &mut Vec<usize>) {
        let i = self.slots.remove(&key).unwrap() as usize;
        if matches!(key, BeaconOrder::Stand(..)) {
            self.stands.remove(&key);
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconStandsChanged, 1);
        }
        if let Source::Bloom { first, len, .. } = b.sources[i] {
            self.spare_members.entry(len).or_default().push(first);
        }
        if b.live[i] != u32::MAX {
            self.edit_live(key, true, None);
        }
        let last = b.built.len() - 1;
        let grid = b.grid.as_mut().unwrap();
        grid.unfile(&b.built[i], i as u32, dirty);
        if i != last {
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconEntriesKept, 1);
            let moved = grid.order[last];
            self.slots.insert(moved, i as u32);
            if b.live[last] != u32::MAX {
                let rank = self.rank(moved);
                self.live[rank].1 = i as u32;
            }
            grid.unfile(&b.built[last], last as u32, dirty);
            grid.file(&b.built[last], i as u32, dirty);
        }
        grid.order.swap_remove(i);
        b.built.swap_remove(i);
        b.built_scent.swap_remove(i);
        b.sources.swap_remove(i);
        b.live.swap_remove(i);
    }

    fn stand(
        &mut self,
        b: &mut Beacons,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        full: f64,
        at: usize,
        dirty: &mut Vec<usize>,
    ) -> bool {
        let Some(st) = fv.stands.get(at) else { return false };
        let key = BeaconOrder::stand(st);
        if let Some(&i) = self.slots.get(&key) {
            let i = i as usize;
            if let Source::Stand { at: pos, species, .. } = &mut b.sources[i] {
                if *species != st.species {
                    self.remove(b, key, dirty);
                } else {
                    *pos = at as u32;
                    let was = b.live[i] != u32::MAX;
                    let Some(r) = b.reread(view, fv, full, i) else { return false };
                    if r.changed {
                        #[cfg(feature = "profile")]
                        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconStandsChanged, 1);
                        let live = b.live[i] != u32::MAX;
                        if was != live {
                            self.edit_live(key, was, live.then_some(i as u32));
                        }
                        b.grid.as_ref().unwrap().mark(&b.built[i], dirty);
                    }
                    return true;
                }
            }
        }
        if let Some(entry) = Beacons::stand_beacon(view, fv, full, at) {
            self.insert(b, key, entry, dirty);
        }
        true
    }

    fn flower(fv: &FloraView<'_>, slot: u32) -> Option<Flower> {
        let f = fv.cover.in_slot(slot as usize)?;
        (f.spur == SpurPhase::Flower).then(|| Flower {
            name: fv.cover.bloom_of(f.face),
            face: f.face,
            nectar: (if f.in_flower() { f.nectar } else { 0.0 }).to_bits(),
        })
    }

    fn set_flower(&mut self, slot: u32, now: Option<Flower>) {
        if let Some(old) = self.flowers.remove(&slot) {
            let group = self.groups.get_mut(&old.name).unwrap();
            group.remove(&slot);
            if group.is_empty() {
                self.groups.remove(&old.name);
            }
        }
        if let Some(now) = now {
            self.flowers.insert(slot, now);
            self.groups.entry(now.name).or_default().insert(slot);
        }
    }

    fn patch_flowers(
        &mut self,
        b: &mut Beacons,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        full: f64,
        listed: &[u32],
        dirty: &mut Vec<usize>,
    ) {
        let mut names = FxHashSet::default();
        if b.reshapes.is_some_and(|stamp| fv.cover.reshapes_listed_since(stamp)) {
            for &slot in listed {
                let old = self.flowers.get(&slot).copied();
                let now = Self::flower(fv, slot);
                if now != old {
                    #[cfg(feature = "profile")]
                    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconFacesChanged, 1);
                    names.extend(old.into_iter().chain(now).map(|f| f.name));
                    self.set_flower(slot, now);
                }
            }
        } else {
            cubarium_voxel::voxel_spot!("beacons.blooms_afresh", {
                b.blooms += 1;
                names.extend(self.groups.keys().copied());
                self.groups.clear();
                self.flowers.clear();
                for (slot, _) in fv.cover.flower_phase_in_slots() {
                    self.set_flower(slot as u32, Self::flower(fv, slot as u32));
                }
                names.extend(self.groups.keys().copied());
            });
        }
        b.reshapes = Some(fv.cover.reshapes());
        if names.is_empty() {
            return;
        }
        // Remove old keys before inserting new ones: a slot swap or bloom merge can hand
        // one group's first flower slot to another group in this same patch.
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_unstable();
        let mut slots = Vec::new();
        for name in &names {
            if let Some(key) = self.bloom_keys.remove(name) {
                self.remove(b, key, dirty);
            }
            if let Some(group) = self.groups.get(name) {
                slots.extend(group.iter().copied());
            }
        }
        let (mut list, mut scent, mut sources, mut members) = Default::default();
        let flowers = slots.into_iter().map(|s| (s as usize, fv.cover.in_slot(s as usize).unwrap()));
        Beacons::bloom_beacons(
            view,
            fv,
            full,
            flowers,
            &mut list,
            &mut scent,
            &mut sources,
            &mut members,
            (1, usize::MAX),
        );
        for ((beacon, q), src) in list.into_iter().zip(scent).zip(sources) {
            let Source::Bloom { first, len, sky_cell } = src else { unreachable!() };
            let faces = &members[first as usize..(first + len) as usize];
            let key = BeaconOrder::Bloom(faces[0].0);
            self.bloom_keys.insert(fv.cover.bloom_of(faces[0].1), key);
            let first = if let Some(first) = self.spare_members.get_mut(&len).and_then(Vec::pop) {
                b.members[first as usize..(first + len) as usize].copy_from_slice(faces);
                first
            } else {
                let first = b.members.len() as u32;
                b.members.extend_from_slice(faces);
                first
            };
            self.insert(b, key, (beacon, q, Source::Bloom { first, len, sky_cell }), dirty);
        }
    }

    fn lit_troops(fv: &FloraView<'_>) -> Vec<(u32, Site)> {
        fv.troops().filter(|(_, tr)| tr.caps.organic > 0.0).map(|(net, tr)| (net, tr.site)).collect()
    }

    /// Networks can reuse an id at a different site. Merge the two id-ordered
    /// lists, updating just the cells that lost or gained a light.
    fn patch_troops(&mut self, b: &mut Beacons, view: &VoxelView<'_>, fv: &FloraView<'_>, dirty: &mut Vec<usize>) {
        if self.lights == fv.troop_lights_revision() {
            return;
        }
        let now = Self::lit_troops(fv);
        let old = std::mem::replace(&mut self.troops, now);
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < self.troops.len() {
            let was = old.get(i).copied();
            let next = self.troops.get(j).copied();
            if was == next {
                i += 1;
                j += 1;
            } else if let Some((net, _)) = was && next.is_none_or(|(n, _)| net <= n) {
                self.remove(b, BeaconOrder::Troop(net), dirty);
                i += 1;
            } else {
                let (net, site) = next.expect("a new troop");
                self.insert(b, BeaconOrder::Troop(net), Beacons::troop_beacon(view, net, site), dirty);
                j += 1;
            }
        }
        self.lights = fv.troop_lights_revision();
    }

    pub fn patch(
        &mut self,
        b: &mut Beacons,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        full: f64,
        listed: &TouchedSince<'_>,
    ) -> bool {
        self.packed.take();
        let mut dirty = Vec::new();
        if let Some(splices) = &listed.splices {
            let mut gone = Vec::new();
            let mut eligible = Vec::new();
            for sp in splices.list() {
                let r = sp.new_range();
                let lo = r.start.checked_sub(1).map_or(Unbounded, |i| Excluded(BeaconOrder::stand(&fv.stands[i])));
                let hi = Excluded(fv.stands.get(r.end).map_or(BeaconOrder::Bloom(0), BeaconOrder::stand));
                // Both lists ascend by (site, place). Only a stand still emitting light
                // or scent keeps its old key. Finish the walk before mutating the set.
                let mut old = self.stands.range((lo, hi)).copied().peekable();
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::add(cubarium_voxel::profile::Count::BeaconStandReads, r.len() as u64);
                for i in r {
                    let st = &fv.stands[i];
                    if st.nectar <= 0.0 {
                        continue;
                    }
                    let key = BeaconOrder::stand(st);
                    while let Some(k) = old.next_if(|&k| k < key) {
                        gone.push(k);
                    }
                    old.next_if_eq(&key);
                    eligible.push(i);
                }
                gone.extend(old);
                for key in gone.drain(..) {
                    self.remove(b, key, &mut dirty);
                }
                for i in eligible.drain(..) {
                    if !self.stand(b, view, fv, full, i, &mut dirty) {
                        return false;
                    }
                }
            }
        }
        for &i in listed.stands.iter() {
            if !self.stand(b, view, fv, full, i as usize, &mut dirty) {
                return false;
            }
        }
        self.patch_troops(b, view, fv, &mut dirty);
        self.patch_flowers(b, view, fv, full, listed.faces, &mut dirty);
        let _cells = b.grid.as_mut().unwrap().refresh_ordered(&b.built, &b.built_scent, &b.live, dirty);
        #[cfg(test)]
        { b.patched_cells += _cells as u64; }
        true
    }
}

impl cubarium_voxel::memory::HeapBytes for SpreadBeacons {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        self.live.heap_bytes(r, p);
        self.troops.heap_bytes(r, p);
        crate::memory::map(r, p, &self.slots);
        crate::memory::map(r, p, &self.flowers);
        crate::memory::map(r, p, &self.bloom_keys);
        self.packed.heap_bytes(r, p);
    }
}
