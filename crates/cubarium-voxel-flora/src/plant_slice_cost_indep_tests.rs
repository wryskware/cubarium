//! **PLANT-SLICE-COST, independent pass: a slice's carried ground runs and seed wheel are
//! the slice's members.**
//!
//! A spread plant step carries two caches from one slice's tick to the next: the ground
//! entries of each slice (runs in a count tree over `x`) and each seed-check phase's waiting
//! sites, filed by slice. What must hold, whatever the mechanism:
//! - the ground entries a slice reads are exactly, and in list order, those whose column
//!   belongs to the slice by its definition (bands: `x · slices / width`; tiles: the tile's
//!   dealt slice, read through [`SliceMap::slice_of`], the one function the module names as
//!   the definition), after any mix of inserts, removals, balanced edits, clones and map
//!   changes ([`ground_runs_are_the_slice_definition_through_edits_clones_and_maps`]);
//! - a phase's bucket hands each pending site back exactly once, at the first take by the
//!   slice that owns it, whatever map, clone or merge came between
//!   ([`seed_buckets_return_each_pending_site_once_to_its_own_slice`]);
//! - a banked site is checked on every tick `t` of its slice's window with
//!   `t mod period = check_phase(site)`, plus once at a shower's end, and on no other tick
//!   ([`every_banked_site_is_checked_on_its_own_ticks_through_a_period_change_and_a_flush`]);
//! - real slice steps with the caches carried end in exactly the saved bytes of steps whose
//!   caches are rebuilt from scratch before every tick, at 1, 2 and 8 threads, through
//!   balanced edits, a flush, a period change, a reload, a clone, slice-count and tile changes
//!   ([`carried_caches_step_as_fresh_caches_through_everything`]).
//!
//! The oracles are written here from the definitions; the cached paths are never the oracle.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World, Wrap};

use crate::seeds::{check_period, check_phase};
use crate::spread::{Active, SeedBucket, SliceMap, slices_of};
use crate::{Command, Flora, FloraConfig, Ground, Site, Species};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;

/// A tiny xorshift: explicit, seeded inputs.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// A slice layout as the config states it: `slices` (1 = whole), `tile` (0 = bands).
#[derive(Clone, Copy, Debug)]
struct Layout {
    slices: u32,
    tile: u32,
    width: u32,
    depth: u32,
    wrap_z: bool,
}

impl Layout {
    fn map(&self) -> SliceMap {
        SliceMap::new(self.slices, self.tile, Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z })
    }

    /// The slice `s` belongs to by definition, `None` for no slice. Bands: `x · slices /
    /// width` for a column inside the world (a band is a run of `x`, and the last ends at the
    /// world's edge, as the band search always did). Tiles: the tile's dealt slice, columns
    /// outside the world clamped to the last one (as the tile search always did).
    fn slice_of(&self, map: &SliceMap, s: Site) -> Option<u32> {
        if self.tile == 0 {
            (s.x < self.width).then(|| (u64::from(s.x) * u64::from(self.slices) / u64::from(self.width)) as u32)
        } else {
            Some(map.slice_of(s.x, s.z))
        }
    }

    /// Slice `k`'s entries of a site-sorted list, by a pass over all of it.
    fn members(&self, map: &SliceMap, k: u32, ground: &[Ground]) -> Vec<u32> {
        if self.slices <= 1 {
            return (0..ground.len() as u32).collect();
        }
        (0..ground.len()).filter(|&i| self.slice_of(map, ground[i].site) == Some(k)).map(|i| i as u32).collect()
    }
}

/// Every slice's ground through the carried index against the definition.
fn check_all(flora: &mut Flora, layout: &Layout, map: &SliceMap, what: &str) {
    assert!(flora.ground.windows(2).all(|p| p[0].site < p[1].site), "{what}: fixture: the list is site-sorted");
    for k in 0..layout.slices.max(1) {
        let act = Active::slice(map.clone(), k);
        let got = flora.ground_slices.members(&act, &flora.ground);
        let want = layout.members(map, k, &flora.ground);
        assert_eq!(got, want, "{what}: slice {k} of {layout:?}");
    }
}

// --------------------------------------------------------------- 1. the ground runs alone

/// **The carried ground runs are the slice definition after every edit.** A deterministic
/// mix of: inserts (some outside the world, some in empty tiles), removals, balanced pairs
/// (one out and one in, in the same `x` slab and across slabs: the list's length and the
/// slab's count unchanged, its members changed), the removal of a whole run, edits at a
/// run's first and last entry, map changes (20 slices of 2-column tiles, 7 of 3, bands of 7,
/// 4 of 1, one tile the world's width, the whole step, and a fresh map with the first map's
/// numbers), and clones edited on their own beside the original. Checked over every slice
/// after each operation, never between the two halves of a balanced pair. Worlds 13 x 5 (no
/// slice count divides it), one column wide, and one row deep; empty and single-entry lists
/// on the way.
#[test]
fn ground_runs_are_the_slice_definition_through_edits_clones_and_maps() {
    for (width, depth, wrap_z, seed) in [(13u32, 5u32, false, 0x51CE_0001u64), (1, 4, true, 0x51CE_0002), (9, 1, false, 0x51CE_0003)] {
        let layouts: Vec<Layout> = [(20, 2), (7, 3), (7, 0), (4, 1), (3, width), (1, 0), (20, 2), (2, 5)]
            .map(|(slices, tile)| Layout { slices, tile, width, depth, wrap_z })
            .into();
        let mut rng = Rng(seed);
        let mut flora = Flora::new(FloraConfig::default());
        let mut li = 0;
        let mut layout = layouts[li];
        let mut map = layout.map();
        let what = |op: &str, n: usize| format!("{width}x{depth}, op {n} ({op})");
        check_all(&mut flora, &layout, &map, &what("empty", 0));
        let fresh_site = |rng: &mut Rng, flora: &Flora| loop {
            // One in eight lands beyond the world's x edge (a deposit off a resized world).
            let x = if rng.below(8) == 0 { width + rng.below(3) as u32 } else { rng.below(u64::from(width)) as u32 };
            let s = site(x, rng.below(4) as u32, rng.below(u64::from(depth)) as u32);
            if flora.ground.binary_search_by_key(&s, |g| g.site).is_err() {
                return s;
            }
        };
        for n in 1..=260usize {
            let op = if flora.ground.len() < 3 { 0 } else { rng.below(12) };
            let name = match op {
                0..=2 => {
                    let s = fresh_site(&mut rng, &flora);
                    flora.expose(&[s]);
                    "insert"
                }
                3 => {
                    let s = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    flora.excavate(s);
                    "remove"
                }
                4 => {
                    // Balanced in one slab: out one, in one at the same x, another slice's
                    // column where there is one.
                    let out = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    flora.excavate(out);
                    let inn = (0..64)
                        .map(|_| site(out.x, rng.below(4) as u32, rng.below(u64::from(depth)) as u32))
                        .find(|s| *s != out && flora.ground.binary_search_by_key(s, |g| g.site).is_err());
                    flora.expose(&[inn.unwrap_or(out)]);
                    "balanced in a slab"
                }
                5 => {
                    let out = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    flora.excavate(out);
                    let inn = fresh_site(&mut rng, &flora);
                    flora.expose(&[inn]);
                    "balanced across slabs"
                }
                6 => {
                    // A whole run: every entry of one slab in one slice.
                    let at = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    let k = layout.slice_of(&map, at);
                    let run: Vec<Site> = flora.ground.iter().map(|g| g.site)
                        .filter(|s| s.x == at.x && layout.slice_of(&map, *s) == k).collect();
                    for s in run {
                        flora.excavate(s);
                    }
                    "a whole run out"
                }
                7 => {
                    // A run's first and last entry (consecutive entries of one slab and one
                    // slice) out, and as many in inside the same slab.
                    let i = rng.below(flora.ground.len() as u64) as usize;
                    let at = flora.ground[i].site;
                    let same = |s: Site| s.x == at.x && layout.slice_of(&map, s) == layout.slice_of(&map, at);
                    let mut lo = i;
                    while lo > 0 && same(flora.ground[lo - 1].site) { lo -= 1; }
                    let mut hi = i;
                    while hi + 1 < flora.ground.len() && same(flora.ground[hi + 1].site) { hi += 1; }
                    let (first, last) = (flora.ground[lo].site, flora.ground[hi].site);
                    flora.excavate(first);
                    if last != first {
                        flora.excavate(last);
                    }
                    for _ in 0..1 + usize::from(last != first) {
                        let inn = (0..64)
                            .map(|_| site(at.x, rng.below(4) as u32, rng.below(u64::from(depth)) as u32))
                            .find(|s| flora.ground.binary_search_by_key(s, |g| g.site).is_err());
                        if let Some(s) = inn {
                            flora.expose(&[s]);
                        }
                    }
                    "a run's ends out, as many in"
                }
                8 => {
                    li = (li + 1) % layouts.len();
                    layout = layouts[li];
                    map = layout.map();
                    "a new map"
                }
                9 | 10 => {
                    // A clone edited on its own (balanced); the original must not see it, and
                    // the clone must not inherit anything stale from the original.
                    let mut twin = flora.clone();
                    let out = twin.ground[rng.below(twin.ground.len() as u64) as usize].site;
                    twin.excavate(out);
                    let inn = fresh_site(&mut rng, &twin);
                    twin.expose(&[inn]);
                    check_all(&mut twin, &layout, &map, &what("the clone after its own edit", n));
                    if op == 10 {
                        flora = twin;
                        "the clone goes on"
                    } else {
                        "the original goes on"
                    }
                }
                _ => {
                    let s = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    flora.excavate(s);
                    let s = fresh_site(&mut rng, &flora);
                    let t = fresh_site(&mut rng, &flora);
                    flora.expose(&[s, t]);
                    "one out, two in"
                }
            };
            check_all(&mut flora, &layout, &map, &what(name, n));
            if n % 50 == 0 {
                // Down to one entry and to none, through the carried runs.
                while flora.ground.len() > 1 {
                    let s = flora.ground[rng.below(flora.ground.len() as u64) as usize].site;
                    flora.excavate(s);
                }
                check_all(&mut flora, &layout, &map, &what("one entry left", n));
                let s = flora.ground[0].site;
                flora.excavate(s);
                check_all(&mut flora, &layout, &map, &what("none left", n));
            }
        }
    }
}

// ----------------------------------------------------------------- 2. the seed buckets alone

/// **A phase's bucket hands back each pending site exactly once, to the first take by the
/// slice that owns it.** A model (a multiset of pending sites) against a bucket through a
/// deterministic mix of arrivals (duplicates included), takes by a random slice of a random
/// map (whole steps, bands, tiles of 1, 2 and 3, fresh maps with an earlier map's numbers),
/// and clones that replace the bucket. Each take must return exactly the model's sites in that
/// slice (as a multiset); a final whole take empties both.
#[test]
fn seed_buckets_return_each_pending_site_once_to_its_own_slice() {
    let (width, depth) = (13u32, 5u32);
    let layouts: Vec<Layout> = [(1, 0), (20, 2), (7, 0), (7, 3), (4, 1), (20, 2), (6, 0)]
        .map(|(slices, tile)| Layout { slices, tile, width, depth, wrap_z: true })
        .into();
    let mut maps: Vec<SliceMap> = layouts.iter().map(|l| l.map()).collect();
    let mut rng = Rng(0x5EED_B0C7);
    let mut bucket = SeedBucket::default();
    let mut pending: Vec<Site> = Vec::new();
    let (mut taken, mut takes) = (0usize, 0usize);
    for n in 0..600 {
        match rng.below(10) {
            0..=4 => {
                let s = if !pending.is_empty() && rng.below(5) == 0 {
                    pending[rng.below(pending.len() as u64) as usize]
                } else {
                    site(rng.below(u64::from(width)) as u32, rng.below(3) as u32, rng.below(u64::from(depth)) as u32)
                };
                bucket.push(s);
                pending.push(s);
            }
            5..=8 => {
                let li = rng.below(layouts.len() as u64) as usize;
                if rng.below(6) == 0 {
                    // The same numbers, a new map (as after a reload).
                    maps[li] = layouts[li].map();
                }
                let (layout, map) = (layouts[li], &maps[li]);
                let k = rng.below(u64::from(layout.slices)) as u32;
                let act = Active::slice(map.clone(), k);
                let (mut want, rest): (Vec<Site>, Vec<Site>) = pending
                    .iter()
                    .partition(|s| layout.slices <= 1 || layout.slice_of(map, **s) == Some(k));
                pending = rest;
                let mut got = bucket.take_due(&act);
                got.sort_unstable();
                want.sort_unstable();
                assert_eq!(got, want, "op {n}: take by slice {k} of {layout:?}");
                taken += got.len();
                takes += 1;
            }
            _ => bucket = bucket.clone(),
        }
    }
    let mut rest = bucket.take_due(&Active::all());
    rest.sort_unstable();
    pending.sort_unstable();
    assert_eq!(rest, pending, "the whole take at the end");
    assert!(bucket.take_due(&Active::all()).is_empty(), "nothing is handed back twice");
    assert!(taken > 100 && takes > 150, "fixture: the takes returned sites ({taken} in {takes})");
}

// ------------------------------------------------------------------------------ fixtures

/// A soil plain: bedrock at `y = 0`, soil at `y = 1..=2` (support faces at `y = 2`), wet or
/// dry, no rain.
fn plain(width: u32, depth: u32, topology: Topology, wet: bool) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 0.25, seed: 11, rain_m_per_s: 0.0, topology, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2u32 {
                if wet {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn deposit(flora: &mut Flora, s: Site, species: Species, organic: f64) {
    let e = flora.config.species(species).energy_density * organic;
    assert!(flora.deposit_seeds(s, species, organic, 0.1 * organic, e), "seeds deposited at {s:?}");
}

// ------------------------------------------------------------- 3. the checks, tick by tick

/// **Every banked site is checked on each tick of its slice's windows that is its phase's,
/// plus once at a shower's end, and on no other tick.** Dry soil, so no seed comes up and
/// every check is counted by the attempt trace (`bank_checks`). The expectation is written
/// from the schedule's definition: slice `k` of `S` steps on the ticks `c` with
/// `c mod E = ⌊k·E/S⌋`, covering the ticks since its last step `(prev, c]`; a site is due on
/// tick `t` when `t mod period = check_phase(site, period)`; on the step whose window holds
/// the shower's end tick, the step's last tick tests every banked site of the slice once
/// (that tick's own due checks are inside that one test).
///
/// Sites deposited mid-clock are due on any tick of the window of their slice's next step,
/// including ticks before the deposit (the old wheel took each tick's bucket in the step's
/// loop over its window, so an arrival filed under a phase that loop has yet to reach is
/// checked in that step: "due now"). The period changes from 10 to 7 ticks mid-clock (the
/// wheel refiles by the new phases); a shower ends mid-clock.
#[test]
fn every_banked_site_is_checked_on_its_own_ticks_through_a_period_change_and_a_flush() {
    const E: u32 = 4;
    const S: u32 = 4;
    let (width, depth) = (11u32, 6u32);
    let mut world = plain(width, depth, Topology::Torus, false);
    let mut config = FloraConfig::default();
    for sp in Species::ALL {
        let s = config.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.seed_max_age_s = 1e12;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
    }
    config.step_every = E;
    config.plant_slices = S;
    config.plant_slice_tile = 2;
    config.groundcover_field = false;
    config.seed_check_s = 10.0 * DT;
    let mut period = check_period(&config);
    assert_eq!(period, 10, "fixture: a ten-tick period");
    let mut flora = Flora::new(config.clone());
    flora.trace_attempts(Some(PAD));
    let layout = Layout { slices: S, tile: 2, width, depth, wrap_z: true };
    let map = layout.map();
    let mut banked: Vec<Site> = Vec::new();
    for x in 0..width {
        for z in 0..depth {
            if (3 * x + z) % 4 == 0 {
                let s = site(x, 2, z);
                deposit(&mut flora, s, PAD, 1.0);
                banked.push(s);
            }
        }
    }
    let checks = |flora: &Flora, s: Site| flora.attempts().and_then(|a| a.sites.get(&s)).map_or(0, |r| r.bank_checks);
    let mut prev = [0u64; S as usize];
    let mut shower: Option<u64> = None;
    let mut total = 0u32;
    for c in 1..=72u64 {
        if c == 22 {
            // Arrivals mid-clock, some in the slice about to step.
            for x in 0..width {
                for z in 0..depth {
                    if (3 * x + z) % 4 == 2 {
                        let s = site(x, 2, z);
                        deposit(&mut flora, s, PAD, 1.0);
                        banked.push(s);
                    }
                }
            }
        }
        if c == 31 {
            config.seed_check_s = 7.0 * DT;
            flora.replace_config(config.clone()).expect("the new period is valid");
            period = check_period(&config);
            assert_eq!(period, 7, "fixture: a seven-tick period");
        }
        if c == 45 {
            // The shower ends on this tick (the clock notes it when the rain it saw stops).
            flora.was_raining = true;
            shower = Some(c);
        }
        let before: Vec<u32> = banked.iter().map(|&s| checks(&flora, s)).collect();
        world.step();
        flora.step_clocked(&mut world, 1);
        assert_eq!((flora.tick(), world.tick()), (c, c), "fixture: the clocks agree");
        assert!(!world.view().is_raining(), "fixture: no real rain");
        let due = (0..S).find(|&k| c % u64::from(E) == u64::from(k * E / S));
        for (i, &s) in banked.iter().enumerate() {
            let k = layout.slice_of(&map, s).unwrap();
            let phase = check_phase(s, period);
            let want = match due {
                Some(d) if d == k => {
                    let flush = shower.is_some_and(|t| prev[k as usize] < t && t <= c);
                    let regular = (prev[k as usize] + 1..=c).filter(|&t| t % period == phase && !(flush && t == c)).count();
                    (regular + usize::from(flush)) as u32
                }
                _ => 0,
            };
            let got = checks(&flora, s) - before[i];
            assert_eq!(got, want, "tick {c}: site {s:?} (slice {k}, phase {phase} of {period}, last step {}) checked {got} times", prev[k as usize]);
            total += got;
        }
        if let Some(d) = due {
            prev[d as usize] = c;
        }
    }
    assert!(flora.stands.is_empty(), "fixture: nothing came up on dry soil");
    assert!(total as usize >= 6 * banked.len(), "fixture: the sites were checked ({total} over {} sites)", banked.len());
}

// ----------------------------------------------------------- 4. real steps, carried vs fresh

/// One layer and its world, stepped on the plant clock.
#[derive(Clone)]
struct Arm {
    flora: Flora,
    world: World,
    threads: usize,
    /// Rebuild every derived cache before each tick (a clone drops the ground runs and
    /// collapses the seed buckets): the from-scratch arm.
    fresh: bool,
    twin: bool,
    /// Ground exposed in the air, waiting for its slice's step to prune it.
    air: Vec<Site>,
    /// Air sites seen pruned, and the same-slab inserts made after them.
    refilled: usize,
}

/// A tile's dealt slice under the arm's current spread map, if it has one that fits.
fn current_map(a: &Arm) -> Option<(Layout, SliceMap)> {
    let wrap = a.world.config().wrap();
    let slices = slices_of(&a.flora.config);
    let tile = a.flora.config.plant_slice_tile;
    let map = a.flora.spread_map.clone()?;
    (slices > 1 && map.fits(slices, tile, wrap))
        .then(|| (Layout { slices, tile, width: wrap.width, depth: wrap.depth, wrap_z: wrap.wrap_z }, map))
}

/// The carried arm's caches against the definitions: every slice's ground through the
/// map the next slice step uses (the same map, so the carried runs are read, not rebuilt),
/// and every site on the seed wheel filed under its own phase, every banked site on it.
fn check_caches(a: &mut Arm, what: &str) {
    if let Some((layout, map)) = current_map(a) {
        check_all(&mut a.flora, &layout, &map, what);
    }
    let p = a.flora.bank_wheel.len() as u64;
    if p == 0 || p != check_period(&a.flora.config) {
        return;
    }
    for (slot, bucket) in a.flora.bank_wheel.iter().enumerate() {
        for s in bucket {
            assert_eq!(check_phase(*s, p), slot as u64, "{what}: {s:?} waits under another phase");
        }
    }
    for g in &a.flora.ground {
        if !g.seeds.is_empty() || g.vine_seeds.is_some() {
            let slot = check_phase(g.site, p) as usize;
            assert!(a.flora.bank_wheel[slot].into_iter().any(|s| *s == g.site), "{what}: banked {:?} is on no wheel", g.site);
        }
    }
}

/// Ground sites of slice `k` under the arm's map, in list order.
fn ground_in(a: &Arm, pick: impl Fn(Option<u32>) -> bool) -> Vec<Site> {
    match current_map(a) {
        Some((layout, map)) => a.flora.ground.iter().map(|g| g.site).filter(|s| pick(layout.slice_of(&map, *s))).collect(),
        None => a.flora.ground.iter().map(|g| g.site).collect(),
    }
}

fn set_slices(a: &mut Arm, slices: u32, tile: u32) {
    let mut c = a.flora.config.clone();
    c.plant_slices = slices;
    c.plant_slice_tile = tile;
    a.flora.replace_config(c).expect("valid slices");
}

/// The outside events before world tick `c` (the same on every arm; each reads its own
/// state, alike so far).
fn events(a: &mut Arm, c: u64, e: u32) {
    let (w, d) = (a.world.config().width, a.world.config().depth);
    // The slice due this tick: slices before it stepped this clock, slices after it not yet.
    let now = current_map(a).and_then(|(l, _)| crate::spread::due(c, e, l.slices));
    // An air site its slice's step pruned: at once one new site in the same x slab, so the
    // slab's count is what it was before the prune and only the prune's mark tells the
    // carried runs that its members moved.
    let pruned: Vec<Site> = a.air.iter().copied().filter(|s| a.flora.ground.binary_search_by_key(s, |g| g.site).is_err()).collect();
    for p in pruned {
        a.air.retain(|s| *s != p);
        let inn = (0..d).map(|z| site(p.x, 2, z)).chain((0..d).map(|z| site(p.x, 4, z)))
            .find(|s| a.flora.ground.binary_search_by_key(s, |g| g.site).is_err());
        if let Some(s) = inn {
            a.flora.expose(&[s]);
            a.refilled += 1;
        }
    }
    // Seeds arriving every few ticks at varied sites (varied phases and slices).
    if c % 5 == 2 {
        let s = site((c as u32 * 7) % w, 2, (c as u32 * 3) % d);
        deposit(&mut a.flora, s, if c % 2 == 0 { TURF } else { PAD }, 0.3);
    }
    let balanced = |a: &mut Arm| {
        // One out of a slice already stepped this clock and one in, in the same x slab, in a
        // slice not yet stepped; then the same across slabs the other way round.
        let k = now.unwrap_or(0);
        let stepped = ground_in(a, |s| s.is_some_and(|s| s < k));
        let waiting = ground_in(a, |s| s.is_some_and(|s| s > k));
        if let Some(&out) = stepped.first() {
            a.flora.excavate(out);
            let inn = (0..d).map(|z| site(out.x, 2, z)).chain((0..d).map(|z| site(out.x, 5, z)))
                .find(|s| *s != out && a.flora.ground.binary_search_by_key(s, |g| g.site).is_err());
            if let Some(s) = inn {
                a.flora.expose(&[s]);
            }
        }
        if let Some(&out) = waiting.last() {
            a.flora.excavate(out);
            // Unsupported (in the air): the slice's own step prunes it.
            let air = site((out.x + w / 2) % w, 5, out.z);
            a.flora.expose(&[air]);
            a.air.push(air);
        }
    };
    match c {
        27 => balanced(a),
        47 => {
            // A balanced edit just before the flush, then the shower ends this tick.
            balanced(a);
            a.flora.was_raining = true;
        }
        55 => {
            let mut cfg = a.flora.config.clone();
            cfg.seed_check_s = 5.0 * DT;
            a.flora.replace_config(cfg).expect("valid period");
        }
        63 => a.flora = crate::snapshot::decode_in_world(&crate::snapshot::encode(&a.flora), &a.world).expect("the save loads"),
        75 => set_slices(a, 7, 2),
        86 if a.twin => {
            // The clone's own edits: a stand dug out and seeds only it receives.
            if let Some(s) = a.flora.stands.last().map(|s| s.site) {
                a.flora.excavate(s);
            }
            deposit(&mut a.flora, site(w - 1, 2, d - 1), PAD, 0.5);
        }
        95 => {
            // A death that empties a tile: every ground entry and stand in columns 0..2 x 0..2.
            let gone: Vec<Site> = a.flora.ground.iter().map(|g| g.site).filter(|s| s.x < 2 && s.z < 2).collect();
            for s in gone {
                a.flora.excavate(s);
            }
        }
        110 => set_slices(a, 1, 2),
        130 => set_slices(a, 7, 2),
        137 => balanced(a),
        150 => set_slices(a, 20, 3),
        175 => set_slices(a, 6, 0),
        183 => balanced(a),
        200 => set_slices(a, 20, 1),
        211 => balanced(a),
        _ => {}
    }
}

fn plant(flora: &mut Flora, world: &World, s: Site, species: Species) {
    let wood = flora.config.species(species).wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site: s, species, wood }), "{species:?} planted at {s:?}");
}

/// Runners of springturf through velvetpad (births that kill a stand in the same step),
/// seed rain of both, a short seed period, some seed attrition; 20 slices of 2-column tiles
/// on a 20-tick clock.
fn fixture(width: u32, depth: u32, topology: Topology) -> (Flora, World) {
    const E: u32 = 20;
    let world = plain(width, depth, topology, true);
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
        s.seed_attrition_per_s = 0.002;
    }
    c.step_every = E;
    // An authored count above the clock length still steps one slice per tick, including after load.
    c.plant_slices = E + 1;
    c.plant_slice_tile = 2;
    c.groundcover_field = false;
    c.seed_check_s = 9.0 * DT;
    let t = &mut c.springturf;
    t.propagule_rate = 0.05;
    t.clonal_share = 0.6;
    t.runner_reach = 1;
    t.runners_overtop = true;
    t.overtop_covers = vec![PAD];
    let mut flora = Flora::new(c);
    for x in (0..width).step_by(4) {
        for z in (0..depth).step_by(3) {
            plant(&mut flora, &world, site(x, 2, z), TURF);
        }
    }
    for x in (2..width).step_by(5) {
        let s = site(x, 2, (x + 1) % depth);
        if flora.stands_at(s).is_empty() {
            plant(&mut flora, &world, s, PAD);
        }
    }
    (flora, world)
}

/// **Real slice steps with carried caches end in the saved bytes of steps from fresh
/// caches**, tick by tick, at 1, 2 and 8 threads, through: balanced edits in a slice already
/// stepped this clock and one not yet stepped (one in the air, pruned by its slice's own
/// step), a balanced edit just before a shower's end (the flush), seed arrivals at every
/// phase, a seed period change mid-clock, a save and load mid-clock, a clone edited on its
/// own beside its original, a tile emptied, slice counts 20 -> 7 -> 1 -> 7 -> 20 (tiles of 3)
/// -> 6 bands -> 20 (tiles of 1). Before every tick each carried arm's caches are checked
/// against the definitions ([`check_caches`]). The fresh arm drops both caches before every
/// tick, so it is what the step does with no carry at all.
fn carried_against_fresh(width: u32, depth: u32, topology: Topology) {
    const E: u32 = 20;
    let (flora, world) = fixture(width, depth, topology);
    let arm = |threads, fresh| Arm { flora: flora.clone(), world: world.clone(), threads, fresh, twin: false, air: Vec::new(), refilled: 0 };
    let mut arms = vec![arm(1, false), arm(1, true), arm(2, false), arm(8, false)];
    let what = format!("{width}x{depth} {topology:?}");
    for c in 1..=240u64 {
        if c == 85 {
            let twins: Vec<Arm> = arms.iter().map(|a| Arm { twin: true, ..a.clone() }).collect();
            arms.extend(twins);
        }
        for a in &mut arms {
            events(a, c, E);
            if !a.fresh {
                check_caches(a, &format!("{what}, before tick {c} ({} threads, twin {})", a.threads, a.twin));
            }
            if a.fresh {
                a.flora = a.flora.clone();
            }
            a.world.step();
            a.flora.step_clocked(&mut a.world, a.threads);
        }
        for twin in [false, true] {
            let mut saved = arms.iter().filter(|a| a.twin == twin).map(|a| (a.threads, a.fresh, crate::snapshot::encode(&a.flora)));
            if let Some((_, _, first)) = saved.next() {
                for (threads, fresh, bytes) in saved {
                    assert!(bytes == first, "{what}, tick {c}: the arm at {threads} threads (fresh {fresh}, twin {twin}) saved other bytes than the carried one-thread arm");
                }
            }
        }
    }
    assert!(arms[0].refilled >= 1, "fixture: air sites were pruned by their slices and refilled ({}, {:?} waiting)", arms[0].refilled, arms[0].air);
    let one = &arms[0].flora;
    let l = &one.view().ledger;
    assert!(l.clonal_births[TURF.index()] >= 3, "fixture: runners were born ({})", l.clonal_births[TURF.index()]);
    assert!(l.seeds_landed.iter().sum::<u64>() >= 3, "fixture: seeds landed ({:?})", l.seeds_landed);
    let twin = arms.iter().find(|a| a.twin).expect("twins");
    assert!(crate::snapshot::encode(&twin.flora) != crate::snapshot::encode(one), "fixture: the clone's own edit made it differ");
}

#[test]
fn carried_caches_step_as_fresh_caches_through_everything() {
    carried_against_fresh(13, 5, Topology::Ring);
}

/// The same on a torus, and on a world one tile (two columns) wide.
#[test]
fn carried_caches_step_as_fresh_caches_on_a_torus_and_a_narrow_world() {
    carried_against_fresh(12, 6, Topology::Torus);
    carried_against_fresh(2, 7, Topology::Ring);
}
