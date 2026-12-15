//! **STEP3-ENCODE: encode only what a snapshot's flora description names** (the render
//! rebuild's step 3, package C).
//!
//! Each snapshot carries how its flora differs from the fill the encoder last read
//! ([`super::super::snapshot::flora_changes`]). When it says so exactly
//! ([`StandChanges`]), a version visits only:
//!
//! - **the stands it lists** (`stands`: every position of a new run and every stand a take
//!   moved), recovering what left from the replaced runs and the removed identities;
//! - **their dependants**, stands whose picture reads another's without a write to their own:
//!   a fungus drawn beside the plant on its face, or beside a neighbour's (it reads the plant
//!   and the support on its own and the four faces round it, `stand::drawn_site`), a plant
//!   beneath read through the top plant's shape (RENDER-UNDER), a glowcap through the dead wood
//!   of the face it is drawn on (`stand::model_inputs_of`). Visit the plant beneath a listed
//!   plant directly in the stand list. Use [`Track`]'s `roots` to find dependants of changes
//!   to plant occupancy, log visibility and terrain. With `ground_all` revisit every glowcap;
//! - **the slots whose fade is due** ([`Track`]'s queue): a fade's end settles its record, a
//!   leaving one's removes it.
//!
//! Everything else is what the last version drew: an unlisted stand is the stand the
//! description maps it from (but for its drink receipt, which nothing drawn reads). The
//! visited stands go through the same compare, in the same (ascending) order, as the full
//! walk, so slots, shapes, rows and records come out as the full walk makes them. A whole
//! description, a reader at another base, a settle (a load or a jump), a whole material lane,
//! or a [`Track`] that does not describe the last version's list all take the full walk,
//! which rebuilds the [`Track`].
//!
//! **The vine tiles** ([`VineMirror`]): a version whose covered faces moved recomputes only the
//! air voxels in front of those faces and of the faces whose neighbour mask reads them, from
//! the cover as it stands; a vine whose dormancy or root moved has every face it owns
//! revisited. Which faces moved comes from comparing each slot's tile inputs with a mirror
//! (the description's face list misses owners handed on and root arches laid); the whole
//! redraw stays for whole descriptions and fresh shadows.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::ops::Range;
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{Face, FaceDir, FaceDraw, FaceLayer, FloraView, Site, Species, Splices, Stand, StandView, VineId};

use super::super::feed::Lane;
use crate::sink::gpu::pack_timer;
use super::super::snapshot::flora_changes::StandChanges;
use super::{Encoded, Encoder, Instance, Pre, SlotChange, BIT_LEAVING, NO_SHAPE, PAR_STANDS, change, lib_has, settle_record};
use crate::voxel::vine;

/// A material list longer than this takes the full walk (a large edit: the reverse lookup
/// would cost more than the walk).
const TERRAIN_CAP: usize = 1 << 16;

/// The four faces round a site at its height, as `stand::drawn_site` turns through them.
const BESIDE: [(i64, i64); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// What a stand's dependants are found by: its site, its place, and whether it is a glowcap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placed {
    site: Site,
    place: FaceLayer,
    glowcap: bool,
}

impl Placed {
    const NONE: Placed = Placed { site: Site { x: 0, y: 0, z: 0 }, place: FaceLayer::Plant, glowcap: false };

    fn reads_others(&self) -> bool {
        self.place != FaceLayer::Plant || self.glowcap
    }

    fn of(s: &Stand) -> Placed {
        Placed { site: s.site, place: s.place, glowcap: s.species == Species::Glowcap }
    }
}

/// A slot whose fade ends at `end` (frame-clock seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Due {
    end: f64,
    slot: u32,
}

impl Eq for Due {}

impl Ord for Due {
    fn cmp(&self, o: &Self) -> Ordering {
        self.end.total_cmp(&o.end).then(self.slot.cmp(&o.slot))
    }
}

impl PartialOrd for Due {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// **What the encoder keeps to find a version's stands from the description** (module note),
/// as of the last version encoded.
#[derive(Default)]
pub(super) struct Track {
    /// Whether it describes the stand list the encoder last encoded.
    valid: bool,
    /// One entry per stand of that list, by index.
    placed: Vec<Placed>,
    /// Sites with dependants. Each value hints at the first stand there.
    /// A splice can shift the index without changing this site's occupants.
    roots: FxHashMap<Site, usize>,
    /// The ripe bloomcrowns the fine pass draws: indices in the stand list, ascending, and
    /// their ids in the same order.
    fine: Vec<u32>,
    pub(super) fine_ids: Vec<u64>,
    /// MYC-DRAW: the troop caps the fine pass draws, after the stands' (`Encoder::walk_caps`).
    pub(super) cap_fine: Vec<u64>,
    /// Last published draw rows, evicted on upsert or slot release.
    pub(super) fine_rows: FineRows,
    /// Fades due, soonest first (entries a later record replaced are skipped when popped).
    due: BinaryHeap<Reverse<Due>>,
    /// Stands with no model that draw nothing ([`Encoded::unmodelled`]).
    pub(super) unmodelled: FxHashSet<u64>,
}

/// Keep the last packet in draw order. The current list usually agrees with it
/// for long runs. At a splice the live slot tells us where to resume. A slot
/// that changed or went away has no reusable row, even across skipped packets.
#[derive(Default)]
pub(super) struct FineRows {
    rows: Arc<Vec<super::super::PlantSlot>>,
    by_slot: Vec<u32>,
    pub(super) dirty: bool,
}

impl FineRows {
    const ABSENT: u32 = u32::MAX;

    pub(super) fn clear(&mut self) {
        self.rows = Arc::default();
        self.by_slot.clear();
        self.dirty = true;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_slot.iter().filter(|&&i| i != Self::ABSENT).count()
    }

    pub(super) fn invalidate(&mut self, slot: u32) {
        if let Some(i) = self.by_slot.get_mut(slot as usize) {
            *i = Self::ABSENT;
        }
        // A previously hidden stand may have gained its first slot.
        self.dirty = true;
    }

    pub(super) fn publish(&mut self, enc: &Encoder) -> Arc<Vec<super::super::PlantSlot>> {
        let mut made = 0;
        let mut lookups = 0;
        if self.dirty {
            let (stands, caps) = (&enc.track.fine_ids, &enc.track.cap_fine);
            let mut out = Vec::with_capacity(stands.len() + caps.len());
            let mut next = if stands.is_empty() && caps.is_empty() { Vec::new() } else { vec![Self::ABSENT; enc.slots.stand.len()] };
            let mut cursor = 0;
            for &id in stands.iter().chain(caps) {
                // Only splices, hidden plants and changed slots need the ID map.
                // Advance even past an invalidated match to keep the next run aligned.
                let aligned = self.rows.get(cursor).filter(|r| r.stand == id);
                cursor += usize::from(aligned.is_some());
                let row = if let Some(row) = aligned.filter(|r| self.by_slot[r.plant as usize] != Self::ABSENT) {
                    *row
                } else {
                    lookups += 1;
                    let Some(slot) = enc.slots.get(id) else { continue };
                    let at = self.by_slot.get(slot as usize).copied().unwrap_or(Self::ABSENT);
                    if let Some(row) = self.rows.get(at as usize).filter(|r| r.stand == id) {
                        cursor = at as usize + 1;
                        *row
                    } else {
                        let Some(row) = enc.fine_plant(id, slot) else { continue };
                        made += 1;
                        row
                    }
                };
                next[row.plant as usize] = out.len() as u32;
                out.push(row);
            }
            self.by_slot = next;
            self.rows = Arc::new(out);
            self.dirty = false;
        }
        pack_timer::count!("#fine id lookups", lookups);
        pack_timer::count!("#fine rows made", made);
        pack_timer::count!("#fine rows sent", self.rows.len());
        self.rows.clone()
    }
}

/// The four sites beside `site` at its height (`x` round the ring, `z` within the world).
fn beside(site: Site, w: u32, d: u32) -> impl Iterator<Item = Site> {
    BESIDE.into_iter().filter_map(move |(dx, dz)| {
        let x = (i64::from(site.x) + dx).rem_euclid(i64::from(w.max(1))) as u32;
        let z = i64::from(site.z) + dz;
        (z >= 0 && z < i64::from(d)).then_some(Site { x, y: site.y, z: z as u32 })
    })
}

/// The stands on `site`, as a range of the list (sorted by `(site, place)`).
fn on_site(stands: StandView<'_>, site: Site) -> Range<usize> {
    let a = stands.partition_point(|s| s.site < site);
    let b = a + stands.range(a..).take_while(|s| s.site == site).count();
    a..b
}

/// FINE-PLANTS: whether the fine pass draws `s`: a stand of one of `species`
/// (`render.fine.plants`; the rule of `voxel::fine_bloomcrowns`).
pub(super) fn fine_bloomcrown(s: &Stand, species: &[Species]) -> bool {
    species.contains(&s.species)
}

/// Up to three entries at a root. Validate a remembered index after a
/// splice, repairing only shifted sites that are actually requested.
fn at_root(placed: &[Placed], site: Site, hint: &mut usize) -> Range<usize> {
    if placed.get(*hint).is_none_or(|p| p.site != site) {
        *hint = placed.partition_point(|p| p.site < site);
    }
    while *hint > 0 && placed[*hint - 1].site == site {
        *hint -= 1;
    }
    let n = placed[*hint..].iter().take_while(|p| p.site == site).count();
    *hint..*hint + n
}

impl Track {
    /// Afresh from `flora`'s stand list (after a full walk).
    fn rebuild(&mut self, flora: FloraView<'_>, species: &[Species]) {
        self.placed.clear();
        self.placed.extend(flora.stands.iter().map(Placed::of));
        self.roots.clear();
        for (i, p) in self.placed.iter().enumerate() {
            if p.reads_others() {
                self.roots.insert(p.site, i);
            }
        }
        self.fine.clear();
        self.fine.extend(flora.stands.iter().enumerate().filter(|(_, s)| fine_bloomcrown(s, species)).map(|(i, _)| i as u32));
        self.fine_ids.clear();
        self.fine_ids.extend(self.fine.iter().map(|&i| flora.stands[i as usize].id));
        self.valid = true;
    }

    /// A consumer can change a stand's stocks, but its identity and species
    /// change only in a replaced run. Carry the retained fine rows together,
    /// moving each index at most once and reading only the new runs of stands.
    fn splice_fine(&mut self, edit: &Splices, stands: StandView<'_>, species: &[Species], births: usize) -> usize {
        if edit.is_identity() || species.is_empty() {
            return 0;
        }
        let mut rebuilt = 0;
        let mut fine = Vec::with_capacity(self.fine.len() + births);
        let mut ids = Vec::with_capacity(self.fine_ids.len() + births);
        let mut at = 0;
        for r in edit.list() {
            let end = at + self.fine[at..].partition_point(|&i| i < r.old);
            fine.extend(self.fine[at..end].iter().map(|&i| r.new - (r.old - i)));
            ids.extend_from_slice(&self.fine_ids[at..end]);
            at = end + self.fine[end..].partition_point(|&i| i < r.old + r.old_len);
            for (i, stand) in r.new_range().zip(stands.range(r.new_range())) {
                if fine_bloomcrown(stand, species) {
                    rebuilt += 1;
                    fine.push(i as u32);
                    ids.push(stand.id);
                }
            }
        }
        fine.extend(self.fine[at..].iter().map(|&i| edit.to_len - (edit.from_len - i)));
        ids.extend_from_slice(&self.fine_ids[at..]);
        self.fine = fine;
        if self.fine_ids != ids {
            self.fine_rows.dirty = true;
            self.fine_ids = ids;
        }
        rebuilt
    }

    /// Only fungi can read a neighbouring face. A plant beneath reads
    /// just its own face. Dead wood matters to glowcaps alone.
    fn affected(&mut self, site: Site, w: u32, d: u32, ground: bool, visit: &mut Vec<u32>) -> bool {
        let n = visit.len();
        for q in std::iter::once(site).chain(beside(site, w, d)) {
            let Some(hint) = self.roots.get_mut(&q) else { continue };
            for i in at_root(&self.placed, q, hint) {
                let p = self.placed[i];
                if q != site && p.place != FaceLayer::Fungus {
                    continue;
                }
                let reads = if ground { p.glowcap } else { p.place != FaceLayer::Plant };
                if reads {
                    visit.push(i as u32);
                }
            }
        }
        visit.len() > n
    }

    /// Forget everything (an install, a whole): the next version takes the full walk.
    pub(super) fn clear(&mut self) {
        *self = Track::default();
    }

    pub(super) fn due(&mut self, end: f64, slot: u32) {
        self.due.push(Reverse(Due { end, slot }));
    }
}

/// The sparse walk's numbers this version (the probe's counts).
#[derive(Clone, Copy, Debug, Default)]
pub struct Visits {
    /// Stands the description listed, dependants found, fades due.
    pub listed: usize,
    pub dependants: usize,
    pub due: usize,
}

impl Encoder {
    /// **The instances of one version from `c`** (module note), or `false` (nothing done) when
    /// the description cannot be followed and the full walk is to run.
    #[allow(clippy::too_many_arguments)]
    /// EDITOR-VANISH: `still`, the version's changes were made with the world not running:
    /// the visited stands' changes are recorded settled and a dropped slot is removed at once.
    pub(super) fn instances_sparse(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, c: &StandChanges, material: &Lane, now: f64, t0: f32, still: bool, out: &mut Encoded) -> bool {
        let cw = view.config;
        let (w, d) = (cw.width, cw.depth);
        let stands = flora.stands;
        if !self.track.valid
            || self.track.placed.len() != c.old_len as usize
            || stands.len() != c.new_len as usize
            || material.whole
            || material.cells.len() > TERRAIN_CAP
        {
            return false;
        }
        // Fades due, before anything moves (a slot whose stand cannot be found sends the
        // version down the full walk).
        let mut due_at: Vec<u32> = Vec::new();
        let mut due_leaving: Vec<u32> = Vec::new();
        let mut popped: Vec<Due> = Vec::new();
        while let Some(&Reverse(top)) = self.track.due.peek() {
            if !(now >= top.end) {
                break;
            }
            self.track.due.pop();
            let Some(l) = self.live.get(&top.slot) else { continue };
            if l.fade_end != Some(top.end) {
                continue;
            }
            popped.push(top);
            if l.rec.leaving() {
                due_leaving.push(top.slot);
                continue;
            }
            let id = l.rec.stand_id();
            // MYC-DRAW: a troop cap's fade ends when the caps are walked, every version.
            if crate::voxel::stand::is_cap(id) {
                continue;
            }
            // By its site (a stand that moved place, beneath to top, is still on it).
            match on_site(stands, l.stand.site).find(|&i| stands[i].id == id) {
                Some(i) => due_at.push(i as u32),
                None if c.removed.binary_search(&id).is_ok() => {}
                None => {
                    for p in popped {
                        self.track.due.push(Reverse(p));
                    }
                    return false;
                }
            }
        }
        pack_timer::lap!("instances: fades");
        pack_timer::count!("#due slots", due_at.len() + due_leaving.len());
        // The list's edit: the replaced runs' entries out of the lookups, the new ones in.
        let mut visit: Vec<u32> = Vec::with_capacity(c.stands.len() + due_at.len());
        // StandChanges includes every new splice position, even across refills.
        // No second copy of those indices to sort and deduplicate.
        visit.extend_from_slice(&c.stands);
        let listed = visit.len();
        let mut plants: Vec<Site> = Vec::new();
        let mut splice_stands = 0;
        if let Some(s) = &c.splices {
            let Track { placed, roots, .. } = &mut self.track;
            let mut changed = Vec::new();
            s.apply_in_place(placed, Placed::NONE, |old, new, slots| {
                splice_stands += new.len();
                debug_assert!(new.clone().all(|i| c.stands.binary_search(&(i as u32)).is_ok()));
                for (slot, st) in slots.iter_mut().zip(stands.range(new)) {
                    *slot = Placed::of(st);
                }
                // Most replacements are growth in place. A site enters or
                // leaves the root index only when a layer actually moves.
                for (k, p) in old.iter().enumerate() {
                    if slots.get(k) == Some(p) {
                        continue;
                    }
                    if p.place == FaceLayer::Plant {
                        plants.push(p.site);
                    }
                    if p.reads_others() {
                        changed.push(p.site);
                    }
                }
                for (k, p) in slots.iter().enumerate() {
                    if old.get(k) == Some(p) {
                        continue;
                    }
                    if p.place == FaceLayer::Plant {
                        plants.push(p.site);
                    }
                    if p.reads_others() {
                        changed.push(p.site);
                    }
                }
            });
            for site in changed {
                let i = placed.partition_point(|p| p.site < site);
                if placed[i..].iter().take_while(|p| p.site == site).any(Placed::reads_others) {
                    roots.insert(site, i);
                } else {
                    roots.remove(&site);
                }
            }
        }
        pack_timer::lap!("instances: splice");
        pack_timer::count!("#listed stands", listed);
        pack_timer::count!("#splice stands", splice_stands);
        pack_timer::count!("#removed stands", c.removed.len());
        // A fungus reads only presence (stand::drawn_site). The splice above
        // covers both ends of every change of occupancy. A take outside a
        // splice only changes stocks. The plant beneath also reads the top
        // plant's shape, so visit it even for growth in place. In (site, place)
        // order it follows the plant, possibly with a fungus between them.
        let before = visit.len();
        let placed = &self.track.placed;
        for &i in &c.stands {
            let p = placed[i as usize];
            if p.place != FaceLayer::Plant {
                continue;
            }
            let mut j = i as usize + 1;
            while j < placed.len() && placed[j].site == p.site {
                if placed[j].place == FaceLayer::Under {
                    visit.push(j as u32);
                }
                j += 1;
            }
        }
        for &t in &material.cells {
            let (x, y, z) = (t % w, (t / w) % cw.height, t / (w * cw.height));
            for y in [Some(y), y.checked_sub(1)].into_iter().flatten() {
                plants.push(Site { x, y, z });
            }
        }
        plants.sort_unstable();
        plants.dedup();
        pack_timer::lap!("instances: find sites");
        pack_timer::count!("#neighbour searches", plants.len());
        let before_faces = visit.len();
        let watched = plants.iter().filter(|&&site| self.track.affected(site, w, d, false, &mut visit)).count();
        pack_timer::lap!("instances: neighbours");
        pack_timer::count!("#watched sites", watched);
        let glow = if c.ground_all {
            let mut n = 0;
            for (&site, hint) in &mut self.track.roots {
                for i in at_root(&self.track.placed, site, hint) {
                    if self.track.placed[i].glowcap {
                        visit.push(i as u32);
                        n += 1;
                    }
                }
            }
            n
        } else {
            // The mark walk compares the same detritus_visible(dead_wood)
            // as models and glyphs, including hidden logs. After a reset
            // there's no comparison to reuse, so check every listed site.
            let sites = self.stands.log_changes().unwrap_or(&c.ground);
            pack_timer::count!("#log searches", sites.len());
            sites.iter().filter(|&&site| self.track.affected(site, w, d, true, &mut visit)).count()
        };
        pack_timer::lap!("instances: glowcaps");
        pack_timer::count!("#glow sites", glow);
        pack_timer::count!("#ground all", u8::from(c.ground_all));
        let dependants = visit.len() - before;
        // Keep the ranks found by the face and log searches before deduplication.
        // A listed stock change can be on the very same stand. A due fade alone
        // doesn't move it. After a reset, resolve every visited perch afresh.
        let reuse = !still && !c.ground_all && self.stands.log_changes().is_some();
        let mut moved = if reuse { visit[before_faces..].to_vec() } else { Vec::new() };
        moved.sort_unstable();
        visit.extend_from_slice(&due_at);
        visit.sort_unstable();
        visit.dedup();
        self.visits = Visits { listed, dependants, due: due_at.len() + due_leaving.len() };
        pack_timer::lap!("instances: sort");
        pack_timer::count!("#dependant visits", dependants);
        pack_timer::count!("#visited stands", visit.len());

        // The compare, as the full walk makes it, on the visited stands alone.
        let settle = false;
        let mut pre = std::mem::take(&mut self.pre);
        {
            let judge = self.judge(now, settle);
            let one = |&i: &u32| {
                let s = &stands[i as usize];
                let keep = reuse && s.species == Species::Glowcap && moved.binary_search(&i).is_err();
                judge.pre(view, flora, s, keep)
            };
            match &self.pool {
                Some(pool) if visit.len() >= PAR_STANDS => pool.install(|| visit.par_iter().with_min_len(PAR_STANDS).map(one).collect_into_vec(&mut pre)),
                _ => {
                    pre.clear();
                    pre.extend(visit.iter().map(one));
                }
            }
        }
        pack_timer::lap!("instances: compare");
        self.seen.clear();
        let (mut caps, mut reused) = (0, 0);
        for (&i, p) in visit.iter().zip(pre.drain(..)) {
            let stand = &stands[i as usize];
            if stand.species == Species::Glowcap && let Pre::Drawn(w, ..) = &p {
                caps += 1;
                reused += usize::from(w.reused_perch);
            }
            self.track.unmodelled.remove(&stand.id);
            self.walk_one(view, flora, stand, p, now, t0, settle || still, out);
        }
        self.pre = pre;
        // MYC-DRAW: the troops' caps, their own range, walked whole after the stands.
        let caps_gone = self.walk_caps(view, flora, now, t0, settle || still, out);
        pack_timer::lap!("instances: apply");
        pack_timer::count!("#glowcap draws", caps);
        pack_timer::count!("#perches reused", reused);
        pack_timer::count!("#draw upserts", out.upserts.len());
        let rebuilt = c.splices.as_ref().map_or(0, |s| self.track.splice_fine(s, stands, &self.fine_species, c.inserted.len()));
        pack_timer::lap!("instances: fine list");
        pack_timer::count!("#fine ids rebuilt", rebuilt);
        // The slots no stand claimed: the stands gone, those drawn as nothing now, the fades
        // that ended leaving.
        let mut unseen: Vec<u32> = Vec::new();
        for &id in &c.removed {
            self.track.unmodelled.remove(&id);
            unseen.extend(self.slots.get(id));
        }
        for &i in &visit {
            unseen.extend(self.slots.get(stands[i as usize].id));
        }
        unseen.extend_from_slice(&due_leaving);
        unseen.extend_from_slice(&caps_gone);
        unseen.sort_unstable();
        unseen.dedup();
        unseen.retain(|s| !self.seen.contains(s));
        self.leave_unseen(&unseen, now, t0, settle, still, out);
        pack_timer::lap!("instances: unseen");
        pack_timer::count!("#unseen slots", unseen.len());
        true
    }

    /// The full walk's bookkeeping for the sparse one: the lookups and the fine list from
    /// `flora`. The fade queue holds every fade the walk began (each is queued where it
    /// begins); the ones the walk saw end leave it here.
    pub(super) fn track_full(&mut self, _view: &VoxelView<'_>, flora: FloraView<'_>, now: f64) {
        self.track.rebuild(flora, &self.fine_species);
        while self.track.due.peek().is_some_and(|d| now >= d.0.end) {
            self.track.due.pop();
        }
        self.visits = Visits { listed: flora.stands.len(), dependants: 0, due: 0 };
        crate::sink::gpu::pack_timer::count!("#visited stands", flora.stands.len());
    }

    /// One stand's answer from the compare taken in (the full walk's body).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_one(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand, p: Pre, now: f64, t0: f32, settle: bool, out: &mut Encoded) {
        let (want, judged) = match p {
            Pre::Hidden(unmodelled) => {
                if unmodelled {
                    self.track.unmodelled.insert(stand.id);
                }
                return;
            }
            // A shape made on first use: asked again, now able to make it.
            Pre::Serial => match self.want(view, flora, stand) {
                Some(w) => {
                    let j = self.judge(now, settle).judged(stand, &w);
                    (w, j)
                }
                None => {
                    if lib_has(&self.lib, stand.species).is_none() {
                        self.track.unmodelled.insert(stand.id);
                    }
                    return;
                }
            },
            Pre::Drawn(w, state, j) => {
                if let Some((id, s)) = state {
                    self.states.insert(id, s);
                }
                (w, j)
            }
        };
        self.apply(flora, stand, &want, judged, now, t0, settle, out);
    }

    /// The live slots in `slots` (ascending) that no stand claimed this version: a leaving one
    /// removed once its fade has passed, any other sent leaving (removed at once on a settle,
    /// and on a `still` version: EDITOR-VANISH, a stand dropped while the world does not run
    /// leaves at once; one already leaving keeps its fade).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn leave_unseen(&mut self, slots: &[u32], now: f64, t0: f32, settle: bool, still: bool, out: &mut Encoded) {
        let mut gone = Vec::new();
        for &slot in slots {
            let Some(l) = self.live.get_mut(&slot) else { continue };
            if l.rec.leaving() {
                if settle || l.fade_end.is_none_or(|e| now >= e) {
                    gone.push(slot);
                }
                continue;
            }
            if settle || still {
                gone.push(slot);
                continue;
            }
            let was = l.rec;
            settle_record(&mut l.rec);
            l.rec.bits = (l.rec.bits | BIT_LEAVING) & !super::BIT_SETTLED;
            l.rec.t0 = t0;
            let end = now + self.fade_s;
            l.fade_end = Some(end);
            let rec = l.rec;
            out.upserts.push(rec);
            self.track.due(end, slot);
            self.note(slot, change::LEAVING, Some(&was), Some(&rec));
        }
        gone.sort_unstable();
        for slot in gone {
            let l = self.live.remove(&slot).expect("listed");
            self.states.remove(&l.rec.stand_id());
            self.track.fine_rows.invalidate(slot);
            self.slots.free(slot);
            out.removes.push(slot);
            // What the receiver holds there (`Encoded::freed`), for a merge that sees the slot
            // taken again.
            let held = self.bounds_of(&l.rec);
            out.freed.push((slot, held));
        }
    }

    /// Record what moved in `slot` this version ([`Encoded::changes`]): `was` its record
    /// before, `now` after; their boxes only where the cells may have moved (geometry, a
    /// settle, a leave).
    pub(super) fn note(&mut self, slot: u32, bits: u8, was: Option<&Instance>, now: Option<&Instance>) {
        let boxed = bits & (change::GEOMETRY | change::SETTLED | change::LEAVING) != 0;
        let (was, now) = if boxed { (was.and_then(|r| self.bounds_of(r)), now.and_then(|r| self.bounds_of(r))) } else { (None, None) };
        self.changes.push(SlotChange { slot, bits, was, now });
    }

    /// The cells a record can draw, as a box in world cells (`x` from the anchor, not
    /// wrapped): its shape's and its previous shape's, turned.
    fn bounds_of(&mut self, r: &Instance) -> Option<super::CellBounds> {
        let a = r.anchor;
        let (ax, ay, az) = ((a & 4095) as i32, ((a >> 12) & 1023) as i32, ((a >> 22) & 1023) as i32);
        let q = (r.bits & super::BIT_QUARTER) as u8;
        let mut b: Option<super::CellBounds> = None;
        for s in [r.shape, r.prev_shape] {
            if s == NO_SHAPE {
                continue;
            }
            let Some((lo, hi)) = self.shape_box(s) else { continue };
            let mut nb = super::CellBounds { lo: [i32::MAX; 3], hi: [i32::MIN; 3] };
            for (ox, oz) in [(lo[0], lo[2]), (lo[0], hi[2]), (hi[0], lo[2]), (hi[0], hi[2])] {
                let (dx, dz) = crate::voxel::model::turn(q, ox, oz);
                nb.lo[0] = nb.lo[0].min(ax + dx);
                nb.hi[0] = nb.hi[0].max(ax + dx);
                nb.lo[2] = nb.lo[2].min(az + dz);
                nb.hi[2] = nb.hi[2].max(az + dz);
            }
            nb.lo[1] = ay + lo[1];
            nb.hi[1] = ay + hi[1];
            b = Some(match b {
                None => nb,
                Some(o) => o.union(&nb),
            });
        }
        b
    }

    /// The box of shape `s`'s offsets, unturned (`None`: no cells).
    fn shape_box(&mut self, s: u32) -> Option<([i32; 3], [i32; 3])> {
        let s = s as usize;
        if self.shape_boxes.len() <= s {
            self.shape_boxes.resize(self.shapes.shapes.len().max(s + 1), None);
        }
        if self.shape_boxes[s].is_none() {
            let cells = &self.shapes.shapes.get(s)?.cells;
            if cells.is_empty() {
                return None;
            }
            let mut lo = [i32::MAX; 3];
            let mut hi = [i32::MIN; 3];
            for c in cells {
                for k in 0..3 {
                    lo[k] = lo[k].min(c.offset[k]);
                    hi[k] = hi[k].max(c.offset[k]);
                }
            }
            self.shape_boxes[s] = Some((lo, hi));
        }
        self.shape_boxes[s]
    }
}

/// What a covered face's tile reads of its own record (`vine::face_cell`): the face, its
/// owner (whose dormancy and root it reads), its root arch, its leaf density (the owner
/// awake) and its accent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    face: Face,
    owner: VineId,
    rooted: bool,
    density: vine::Density,
    accent: vine::Accent,
}

impl Slot {
    fn of(f: &cubarium_voxel_flora::CoveredFace) -> Slot {
        Slot { face: f.face, owner: f.owner, rooted: f.rooted, density: vine::density(f.leafiness, false), accent: vine::accent(f.spur) }
    }
}

/// **The vine tile layer's mirror of the cover** (module note): what each storage slot's tile
/// reads of its record, and each vine's dormancy and root, as of the last version encoded.
#[derive(Default)]
pub(super) struct VineMirror {
    valid: bool,
    faces: Vec<Slot>,
    vines: Vec<(VineId, bool, Site)>,
}

impl VineMirror {
    pub(super) fn clear(&mut self) {
        *self = VineMirror::default();
    }

    /// Afresh from `flora`'s cover.
    pub(super) fn rebuild(&mut self, flora: FloraView<'_>) {
        self.faces.clear();
        self.faces.extend(flora.cover.iter().map(Slot::of));
        self.vines.clear();
        self.vines.extend(flora.cover.vines().iter().map(|v| (v.id, v.dormant, v.root)));
        self.valid = true;
    }
}

/// The face one voxel along `(dx, dy, dz)` from `face`, looking the same way (the vine
/// rules' `step_face`): `None` off the world's top or bottom or past a ring's walls.
fn step_face(face: Face, (dx, dy, dz): (i64, i64, i64), world: &cubarium_voxel::Config) -> Option<Face> {
    let y = i64::from(face.y) + dy;
    let z = world.wrap().z(i64::from(face.z) + dz)?;
    if y < 0 || y >= i64::from(world.height) {
        return None;
    }
    let x = (i64::from(face.x) + dx).rem_euclid(i64::from(world.width)) as u32;
    Some(Face::new(x, y as u32, z, face.dir))
}

/// The air voxel in front of `face` (`vine::face_cell`'s), as a texture index.
fn front_of(face: Face, world: &cubarium_voxel::Config) -> Option<u32> {
    let (ox, oy, oz) = face.dir.offset();
    let y = i64::from(face.y) + oy;
    let z = world.wrap().z(i64::from(face.z) + oz)?;
    if y < 0 || y >= i64::from(world.height) {
        return None;
    }
    let x = (i64::from(face.x) + ox).rem_euclid(i64::from(world.width)) as u32;
    Some(cubarium_gpu::voxel::VoxelStaging::index(world.width, world.height, x, y as u32, z) as u32)
}

/// The face of `dir` whose air voxel is `(x, y, z)`, if the world holds one.
fn face_behind(x: u32, y: u32, z: u32, dir: FaceDir, world: &cubarium_voxel::Config) -> Option<Face> {
    let (ox, oy, oz) = dir.offset();
    let fy = i64::from(y) - oy;
    let fz = world.wrap().z(i64::from(z) - oz)?;
    if fy < 0 || fy >= i64::from(world.height) {
        return None;
    }
    let fx = (i64::from(x) - ox).rem_euclid(i64::from(world.width)) as u32;
    Some(Face::new(fx, fy as u32, fz, dir))
}

impl Encoder {
    /// **The vine tiles moved locally** (module note): the voxels to judge again into `cand`.
    /// `false` (nothing done) when there is no mirror to compare with (the whole redraw runs).
    /// Exact whatever the version's description says: the cover itself is compared.
    pub(super) fn vines_local(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64, cand: &mut Vec<u32>) -> bool {
        let world = view.config;
        let cover = &flora.cover;
        let m = &mut self.vine_mirror;
        if !m.valid {
            return false;
        }
        // The slots whose tile inputs moved. The description lists the faces covered, cleared
        // and whose stocks moved (`c.faces`), but not an owner handed on (a sister rooted,
        // `cover.rs` `root_sister`; a contest won, `contest`) or a root arch laid, so every
        // slot's inputs are compared with the mirror's: one pass over the cover's records.
        let n = cover.face_count();
        let mut faces: Vec<Face> = Vec::new();
        faces.extend(m.faces.iter().skip(n).map(|e| e.face));
        m.faces.truncate(n);
        let had = m.faces.len();
        for (s, cf) in cover.iter().enumerate() {
            let e = Slot::of(cf);
            if s >= had {
                m.faces.push(e);
                faces.push(e.face);
            } else if m.faces[s] != e {
                faces.push(m.faces[s].face);
                faces.push(e.face);
                m.faces[s] = e;
            }
        }
        // Vines whose dormancy or root moved, or that came or went: every face they own.
        let vines: Vec<(VineId, bool, Site)> = cover.vines().iter().map(|v| (v.id, v.dormant, v.root)).collect();
        if vines != m.vines {
            let mut moved: FxHashSet<VineId> = FxHashSet::default();
            let (mut i, mut j) = (0, 0);
            while i < vines.len() || j < m.vines.len() {
                match (vines.get(i), m.vines.get(j)) {
                    (Some(a), Some(b)) if a.0 == b.0 => {
                        if a != b {
                            moved.insert(a.0);
                        }
                        i += 1;
                        j += 1;
                    }
                    (Some(a), Some(b)) if a.0 < b.0 => {
                        moved.insert(a.0);
                        i += 1;
                    }
                    (Some(_), Some(b)) => {
                        moved.insert(b.0);
                        j += 1;
                    }
                    (Some(a), None) => {
                        moved.insert(a.0);
                        i += 1;
                    }
                    (None, Some(b)) => {
                        moved.insert(b.0);
                        j += 1;
                    }
                    (None, None) => break,
                }
            }
            faces.extend(m.faces.iter().filter(|e| moved.contains(&e.owner)).map(|e| e.face));
            m.vines = vines;
        }
        if faces.is_empty() {
            return true;
        }
        // The faces whose neighbour mask reads a moved one (`vine::mask`): one step along
        // each in-plane direction, and the side faces a staircase step up or down meets.
        let moved = faces.len();
        for k in 0..moved {
            let f = faces[k];
            for s in vine::plane_steps(f.dir) {
                faces.extend(step_face(f, s, world));
            }
            if !f.dir.is_underside() {
                let (ox, _, oz) = f.dir.offset();
                for dy in [1i64, -1] {
                    faces.extend(step_face(f, (ox * dy, -dy, oz * dy), world));
                }
            }
        }
        let mut voxels: Vec<u32> = faces.iter().filter_map(|&f| front_of(f, world)).collect();
        voxels.sort_unstable();
        voxels.dedup();
        crate::sink::gpu::pack_timer::count!("#vine voxels", voxels.len());
        self.vine_voxels = Some(voxels.len());
        let (w, h) = (world.width, world.height);
        let root = |id: VineId| cover.vine(id).map(|v| v.root);
        let covered = |f: Face| cover.face(f).is_some();
        for &t in &voxels {
            let (x, y, z) = (t % w, (t / w) % h, t / (w * h));
            // The most visible kind wins a voxel (`vine::cells`); each kind is one direction,
            // so one face.
            let mut best: Option<vine::VineCell> = None;
            for dir in FaceDir::ALL {
                let Some(f) = face_behind(x, y, z, dir, world) else { continue };
                let Some(cf) = cover.face(f) else { continue };
                let draw = FaceDraw {
                    face: cf.face,
                    owner: cf.owner,
                    leafiness: cf.leafiness,
                    rooted: cf.rooted,
                    dormant: cover.vine(cf.owner).is_some_and(|v| v.dormant),
                    spur: cf.spur,
                };
                let Some(cell) = vine::face_cell(&draw, world, root(cf.owner), covered) else { continue };
                debug_assert_eq!((cell.x, cell.y, cell.z), (x, y, z));
                if best.is_none_or(|b| cell.kind < b.kind) {
                    best = Some(cell);
                }
            }
            let new = best.filter(|v| v.kind.tiled());
            let old = self.vine_cells.get(&t).copied();
            match new {
                Some(v) => {
                    self.vine_cells.insert(t, v);
                    if self.vine_fades.on() {
                        match old {
                            // EDITOR-VANISH: a still version's tile change shows at once.
                            Some(o) if o.kind == v.kind && !(self.still && o.texel_bytes() != v.texel_bytes()) => {
                                let ((_, ob, oa), (_, nb, na)) = (o.texel_bytes(), v.texel_bytes());
                                self.vine_fades.switch(t, (ob, oa), (nb, na), now);
                            }
                            _ => self.vine_fades.forget(t),
                        }
                    }
                }
                None => {
                    if self.vine_cells.remove(&t).is_some() && self.vine_fades.on() {
                        self.vine_fades.forget(t);
                    }
                }
            }
            cand.push(t);
        }
        true
    }

    /// STEP3-ENCODE: **the vine tiles that differ from the cover's whole redraw** (a check for
    /// tools and tests): each voxel, the tile held and the tile the redraw draws.
    pub fn vine_diff(&self, view: &VoxelView<'_>, flora: FloraView<'_>) -> Vec<(u32, Option<vine::VineCell>, Option<vine::VineCell>)> {
        let c = view.config;
        let root = |id| flora.cover.vine(id).map(|v| v.root);
        let index = |x: u32, y: u32, z: u32| cubarium_gpu::voxel::VoxelStaging::index(c.width, c.height, x, y, z) as u32;
        let want: FxHashMap<u32, vine::VineCell> =
            vine::cells(&flora.cover.draw(), c, root).into_iter().filter(|v| v.kind.tiled()).map(|v| (index(v.x, v.y, v.z), v)).collect();
        let mut out: Vec<_> = want.iter().filter(|(t, v)| self.vine_cells.get(t) != Some(v)).map(|(&t, &v)| (t, self.vine_cells.get(&t).copied(), Some(v))).collect();
        out.extend(self.vine_cells.iter().filter(|(t, _)| !want.contains_key(t)).map(|(&t, &v)| (t, Some(v), None)));
        out
    }

    /// [`Encoder::vine_diff`]'s count.
    pub fn vine_mismatches(&self, view: &VoxelView<'_>, flora: FloraView<'_>) -> usize {
        self.vine_diff(view, flora).len()
    }
}
