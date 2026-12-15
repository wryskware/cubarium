//! **REACH-INDEX, independent tests.** Crowns sit in reusable slots; a birth or death edits only
//! its footprint's columns, and readers resolve slots to dense stand indices on the fly. The
//! requirement is that every reader answers as a full rebuild would: `stands_near(x, z)` lists
//! exactly the stands whose crown box (`site ± max_disc_span`, `x` wrapped, `z` wrapped on a
//! torus and clipped on a ring) covers the column, in ascending dense index, which is the
//! stand list's `(site, place)` order.
//!
//! The oracles are hand-worked lists (crowns of span 0 or 1 set by the fixture) and a brute
//! force over the stand list with a fresh [`Crown::of`], never the index itself. The ground
//! pass is checked against a filter of the whole ground list by [`Active::has`]; the published
//! splices against the lists they claim to turn into each other.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World, Wrap};

use crate::spread::{Active, SliceMap, StandEdits};
use crate::step::insert_sorted_at;
use crate::{Command, Crown, Deposit, DepositKind, FaceLayer, Flora, FloraConfig, Ground, Site, Species, Stand};

/// splitmix64: the tests' own keyed randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The distance round a ring of `n`.
fn ring_dist(d: i64, n: i64) -> i64 {
    let m = d.rem_euclid(n);
    m.min(n - m)
}

/// **The reference**: every stand whose crown box covers column `(x, z)`, in list order.
fn brute(config: &FloraConfig, stands: &[Stand], wrap: Wrap, x: u32, z: u32) -> Vec<u32> {
    let (w, d) = (i64::from(wrap.width), i64::from(wrap.depth));
    stands
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let span = Crown::of(config, s, config.voxel_m).max_disc_span();
            let dx = ring_dist(i64::from(x) - i64::from(s.site.x), w);
            let dz = i64::from(z) - i64::from(s.site.z);
            let dz = if wrap.wrap_z { ring_dist(dz, d) } else { dz.abs() };
            dx <= span && dz <= span
        })
        .map(|(i, _)| i as u32)
        .collect()
}

/// What a reader holding nothing sees at `(x, z)` now.
fn near(flora: &Flora, wrap: Wrap, x: u32, z: u32, what: &str) -> Vec<u32> {
    let v = flora.view();
    let it = v
        .stands_near(i64::from(x), z, wrap.width, wrap.depth)
        .unwrap_or_else(|| panic!("{what}: no current reach index"));
    let n = it.len();
    let got: Vec<u32> = it.collect();
    assert_eq!(n, got.len(), "{what}: ({x}, {z}) the iterator's len is its count");
    got
}

/// Every column against the brute force, off-strip columns empty, and every stand's cached
/// crown a fresh computation of that stand (a reused slot must not lend its old crown).
/// Returns the longest column list.
fn check_all(flora: &Flora, wrap: Wrap, what: &str) -> usize {
    let stands = flora.stands.to_vec();
    let mut longest = 0;
    for z in 0..wrap.depth {
        for x in 0..wrap.width {
            let got = near(flora, wrap, x, z, what);
            assert_eq!(got, brute(&flora.config, &stands, wrap, x, z), "{what}: column ({x}, {z})");
            longest = longest.max(got.len());
        }
    }
    let v = flora.view();
    assert_eq!(v.stands_near(-1, 0, wrap.width, wrap.depth).map(|i| i.count()), Some(0), "{what}");
    assert_eq!(v.stands_near(i64::from(wrap.width), 0, wrap.width, wrap.depth).map(|i| i.count()), Some(0), "{what}");
    assert_eq!(v.stands_near(0, wrap.depth, wrap.width, wrap.depth).map(|i| i.count()), Some(0), "{what}");
    for s in v.stands {
        let c = v.cached_crown(s).unwrap_or_else(|| panic!("{what}: stand {} has no current crown", s.id));
        assert_eq!(*c, Crown::of(&flora.config, s, flora.config.voxel_m), "{what}: stand {}'s crown", s.id);
    }
    longest
}

/// A worldless flora whose stands we edit by hand, its crowns indexed for `wrap`.
struct Bench {
    flora: Flora,
    edits: StandEdits,
    wrap: Wrap,
    next_id: u64,
}

impl Bench {
    /// `config` may hold crown radii outside the ecological range (more than the crown
    /// radius): the index reads only the spans they give, so it is set past validation.
    fn new(config: FloraConfig, wrap: Wrap) -> Bench {
        let mut flora = Flora::new(FloraConfig::default());
        flora.config = config;
        flora.crowns.refresh(&flora.config, &flora.stands, Some(wrap));
        let edits = StandEdits::new(&Active::all(), &flora.stands);
        Bench { flora, edits, wrap, next_id: 1_000 }
    }

    fn stand(&mut self, x: u32, y: u32, z: u32, species: Species, wood: f64, place: FaceLayer) -> Stand {
        let mut s = self.flora.founder_stand(Site { x, y, z }, species, wood, place);
        self.next_id += 1;
        s.id = self.next_id;
        s
    }

    fn index_of(&self, site: Site, place: FaceLayer) -> usize {
        self.flora.stands.iter().position(|s| (s.site, s.place) == (site, place)).expect("fixture: a stand there")
    }

    /// Remove the stands at these dense indices (any order).
    fn die(&mut self, mut gone: Vec<usize>) {
        gone.sort_unstable();
        gone.dedup();
        self.flora.stands.remove_at(&gone);
        self.edits.removed(&self.flora.stands, &gone);
    }

    fn born(&mut self, born: Vec<Stand>) {
        let at = insert_sorted_at(&self.flora.config, &mut self.flora.stands, born);
        self.edits.inserted(&self.flora.stands, &at);
    }

    fn regrow(&mut self, i: usize, wood: f64) {
        self.flora.stands[i].wood = wood;
        self.edits.reread([i..i + 1]);
    }

    /// The step's path: the composed edits applied as splices.
    fn publish(&mut self, what: &str) {
        let (splices, structural) = self.edits.take();
        let wrap = self.wrap;
        assert!(
            self.flora.crowns.refresh_spliced(&self.flora.config, &self.flora.stands, &splices, &structural, wrap, false),
            "{what}: the splices did not fit the cache (it refreshed whole instead)"
        );
    }

    /// A command's path: a refresh with no edit log.
    fn refresh(&mut self) {
        self.flora.crowns.refresh(&self.flora.config, &self.flora.stands, None);
        self.edits = StandEdits::new(&Active::all(), &self.flora.stands);
    }

    /// Hand-worked expectation: the listed columns hold exactly these lists, every other column
    /// none.
    fn expect(&self, cols: &[((u32, u32), &[u32])], what: &str) {
        for z in 0..self.wrap.depth {
            for x in 0..self.wrap.width {
                let want = cols.iter().find(|(c, _)| *c == (x, z)).map_or(&[][..], |(_, l)| *l);
                assert_eq!(near(&self.flora, self.wrap, x, z, what), want, "{what}: column ({x}, {z})");
            }
        }
        check_all(&self.flora, self.wrap, what);
    }
}

/// Every layer of `species` at radius `r` (a fraction of the crown radius).
fn set_radius(config: &mut FloraConfig, species: Species, r: f64) {
    for stage in &mut config.species_mut(species).profile {
        for layer in &mut stage.layers {
            layer.radius = r;
        }
    }
}

/// **A reused slot never answers for its old stand**, by hand: span-0 crowns (each covers only
/// its own column) and one span-1 crown. A death then a birth elsewhere that takes the freed
/// slot; many deaths then many births; a death and a rebirth on the same face in one step with
/// a wider crown, then that crown shrinking in place; the last stand dying and a birth into the
/// empty list; and the first stand ever born, across the x seam and against the z wall.
#[test]
fn a_reused_slot_answers_only_for_the_stand_that_holds_it_now() {
    let (narrow, wide) = (Species::Glowcap, Species::Bloomcrown);
    let mut config = FloraConfig::default();
    for s in Species::ALL {
        set_radius(&mut config, s, 0.0);
    }
    let wood_wide = config.species(wide).wood_max;
    let rv = config.species(wide).crown_radius(wood_wide, config.voxel_m);
    assert!(rv > 0.0, "fixture: the wide species has a crown radius");
    set_radius(&mut config, wide, 1.5 / rv);
    let wood_small = config.species(wide).alive_min;
    let wrap = Wrap { width: 8, depth: 4, wrap_z: false };
    let w0 = config.species(narrow).alive_min * 2.0;

    let mut b = Bench::new(config, wrap);
    {
        let probe = b.stand(2, 1, 2, wide, wood_wide, FaceLayer::Plant);
        assert_eq!(Crown::of(&b.flora.config, &probe, b.flora.config.voxel_m).max_disc_span(), 1, "fixture: span 1");
        let probe = b.stand(2, 1, 2, wide, wood_small, FaceLayer::Plant);
        assert_eq!(Crown::of(&b.flora.config, &probe, b.flora.config.voxel_m).max_disc_span(), 0, "fixture: a small one spans 0");
    }
    let first: Vec<Stand> = [(1, 0), (3, 1), (5, 2), (6, 3)].into_iter().map(|(x, z)| b.stand(x, 1, z, narrow, w0, FaceLayer::Plant)).collect();
    b.born(first);
    b.publish("founders");
    b.expect(&[((1, 0), &[0]), ((3, 1), &[1]), ((5, 2), &[2]), ((6, 3), &[3])], "founders");

    // A death, then in a later step a birth elsewhere: it takes the freed slot.
    b.die(vec![1]);
    b.publish("b dies");
    b.expect(&[((1, 0), &[0]), ((5, 2), &[1]), ((6, 3), &[2])], "b dies");
    let e = b.stand(7, 1, 0, narrow, w0, FaceLayer::Plant);
    b.born(vec![e]);
    b.publish("e born");
    assert!(!b.flora.crowns.reach.slots_dense(), "not vacuous: the birth reused a slot out of dense order");
    b.expect(&[((1, 0), &[0]), ((5, 2), &[1]), ((6, 3), &[2]), ((7, 0), &[3])], "e born");

    // Many deaths, then many births, reusing slots out of order.
    b.die(vec![2, 0, 1]);
    b.publish("three die");
    b.expect(&[((7, 0), &[0])], "three die");
    let born: Vec<Stand> = [(4, 1), (0, 3), (2, 2)].into_iter().map(|(x, z)| b.stand(x, 1, z, narrow, w0, FaceLayer::Plant)).collect();
    b.born(born);
    b.publish("three born");
    b.expect(&[((0, 3), &[0]), ((2, 2), &[1]), ((4, 1), &[2]), ((7, 0), &[3])], "three born");

    // A death and a rebirth on the same face in one step, wider than the old crown.
    let g = b.index_of(Site { x: 2, y: 1, z: 2 }, FaceLayer::Plant);
    b.die(vec![g]);
    let reborn = b.stand(2, 1, 2, wide, wood_wide, FaceLayer::Plant);
    b.born(vec![reborn]);
    b.publish("reborn wide");
    let box1: Vec<((u32, u32), &[u32])> = (1..=3).flat_map(|x| (1..=3).map(move |z| ((x, z), &[1u32][..]))).collect();
    let mut want = box1.clone();
    want.extend([((0, 3), &[0u32][..]), ((4, 1), &[2u32][..]), ((7, 0), &[3u32][..])]);
    b.expect(&want, "reborn wide");
    // The same stand shrinking in place: its footprint leaves the box.
    b.regrow(1, wood_small);
    b.publish("shrunk");
    b.expect(&[((0, 3), &[0]), ((2, 2), &[1]), ((4, 1), &[2]), ((7, 0), &[3])], "shrunk");

    // The last stands die; then a birth into the empty list.
    b.die((0..4).collect());
    b.publish("all dead");
    b.expect(&[], "all dead");
    let k = b.stand(5, 1, 3, narrow, w0, FaceLayer::Plant);
    b.born(vec![k]);
    b.publish("one born after all died");
    b.expect(&[((5, 3), &[0])], "one born after all died");

    // The first stand ever, wide, on the x seam against the z = 0 wall.
    let mut fresh = Bench::new(b.flora.config.clone(), wrap);
    fresh.expect(&[], "empty");
    let m = fresh.stand(0, 1, 0, wide, wood_wide, FaceLayer::Plant);
    fresh.born(vec![m]);
    fresh.publish("first ever");
    fresh.expect(&[((7, 0), &[0]), ((0, 0), &[0]), ((1, 0), &[0]), ((7, 1), &[0]), ((0, 1), &[0]), ((1, 1), &[0])], "first ever");
}

/// **Order is the old order** after every edit of long random sequences: births (some on a
/// face another stand already holds, in another place), deaths, growth that changes a crown's
/// span, a death and a birth elsewhere in one step (a move of slots), several steps' edits
/// composed into one publication, and command refreshes with no edit log; on rings and tori,
/// one narrower than the widest crowns. Every column equals the brute force.
#[test]
fn random_edits_keep_every_column_the_brute_force_list_in_dense_order() {
    let mut config = FloraConfig::default();
    // Each species' crown spans up to 3 columns at its largest wood, less when smaller.
    let species: Vec<Species> = Species::ALL
        .into_iter()
        .filter(|&s| config.species(s).crown_radius(config.species(s).wood_max, config.voxel_m) > 0.0)
        .collect();
    assert!(species.len() >= 3, "fixture: species with crowns");
    for &s in &species {
        let rv = config.species(s).crown_radius(config.species(s).wood_max, config.voxel_m);
        set_radius(&mut config, s, 3.5 / rv);
    }
    let places = [FaceLayer::Plant, FaceLayer::Fungus, FaceLayer::Under];
    let (mut publishes, mut longest, mut reused, mut span_changes, mut seam, mut shared) = (0, 0, 0, 0, 0, 0);
    for (wi, (width, depth, wrap_z)) in [(11u32, 5u32, false), (9, 7, true), (3, 4, true), (16, 3, false)].into_iter().enumerate() {
        let wrap = Wrap { width, depth, wrap_z };
        let mut rng = Rng(0xA11CE + wi as u64);
        let mut b = Bench::new(config.clone(), wrap);
        let wood = |rng: &mut Rng, s: Species| {
            let sc = config.species(s);
            sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min)
        };
        for round in 0..60 {
            let what = format!("world {wi} round {round}");
            let n = b.flora.stands.len();
            let gone: Vec<usize> = (0..n).filter(|_| rng.unit() < 0.12).collect();
            let gone_sites: Vec<(Site, FaceLayer)> = gone.iter().map(|&i| (b.flora.stands[i].site, b.flora.stands[i].place)).collect();
            b.die(gone);
            for i in 0..b.flora.stands.len() {
                if rng.unit() < 0.15 {
                    let s = b.flora.stands[i];
                    let before = Crown::of(&b.flora.config, &s, b.flora.config.voxel_m).max_disc_span();
                    let w = wood(&mut rng, s.species);
                    b.regrow(i, w);
                    let after = Crown::of(&b.flora.config, &b.flora.stands[i], b.flora.config.voxel_m).max_disc_span();
                    span_changes += usize::from(before != after);
                }
            }
            let mut born: Vec<Stand> = Vec::new();
            let taken = |b: &Bench, born: &[Stand], key: (Site, FaceLayer)| {
                b.flora.stands.iter().chain(born).any(|s| (s.site, s.place) == key)
            };
            for _ in 0..rng.below(5) {
                let sp = species[rng.below(species.len() as u64) as usize];
                let place = places[rng.below(3) as usize];
                // Some on a face that holds a stand or just lost one, the rest anywhere.
                let site = match rng.below(4) {
                    0 if !b.flora.stands.is_empty() => b.flora.stands[rng.below(b.flora.stands.len() as u64) as usize].site,
                    1 if !gone_sites.is_empty() => gone_sites[rng.below(gone_sites.len() as u64) as usize].0,
                    _ => Site { x: rng.below(u64::from(width)) as u32, y: 1 + rng.below(2) as u32, z: rng.below(u64::from(depth)) as u32 },
                };
                if taken(&b, &born, (site, place)) {
                    continue;
                }
                let w = wood(&mut rng, sp);
                let s = b.stand(site.x, site.y, site.z, sp, w, place);
                born.push(s);
            }
            b.born(born);
            match rng.below(10) {
                0 | 1 => b.refresh(),
                2 | 3 => continue, // compose with the next round's edits
                _ => b.publish(&what),
            }
            publishes += 1;
            reused += usize::from(!b.flora.crowns.reach.slots_dense());
            longest = longest.max(check_all(&b.flora, wrap, &what));
            let st = &b.flora.stands;
            seam += st
                .iter()
                .filter(|s| Crown::of(&b.flora.config, s, b.flora.config.voxel_m).max_disc_span() > 0 && (s.site.x == 0 || s.site.x == width - 1))
                .count();
            shared += st.iter().zip(st.iter().skip(1)).filter(|(a, b)| a.site == b.site).count();
        }
    }
    // Not vacuous: overlapping crowns, slots out of dense order at reads, crowns that changed
    // span, footprints over the seam, faces shared by two places.
    assert!(publishes >= 150, "publishes {publishes}");
    assert!(longest >= 4, "longest column {longest}");
    assert!(reused >= 50, "reads with slots out of dense order: {reused}");
    assert!(span_changes >= 20, "span changes {span_changes}");
    assert!(seam >= 20, "seam crowns {seam}");
    assert!(shared >= 20, "shared faces {shared}");
}

/// **The ground pass picks a slice's entries exactly**: for random sparse ground lists (rows
/// with gaps, empty tiles, tiles that don't divide the world, a tile wider than it, one-column
/// tiles, bands) with entries added and removed between slices, a slice's entries are the
/// whole list filtered by the slice, in list order.
#[test]
fn a_slices_ground_is_the_filtered_whole_list_after_adds_and_removes() {
    for (ci, (width, depth, wrap_z, tile, slices)) in
        [(37u32, 23u32, true, 5u32, 6u32), (10, 6, false, 16, 3), (12, 9, false, 1, 7), (20, 8, true, 4, 20), (9, 5, false, 0, 4)]
            .into_iter()
            .enumerate()
    {
        let map = SliceMap::new(slices, tile, Wrap { width, depth, wrap_z });
        let mut rng = Rng(0x6A0 + ci as u64);
        let mut ground: Vec<Ground> = Vec::new();
        let mut selected = 0usize;
        for round in 0..25 {
            for k in 0..slices {
                let act = Active::slice(map.clone(), k);
                let want: Vec<u32> = (0..ground.len()).filter(|&i| act.has(ground[i].site)).map(|i| i as u32).collect();
                assert_eq!(act.ground(&ground), want, "case {ci} round {round} slice {k}");
                selected += want.len();
            }
            // Between slices: a burst of new entries (some in tiles that had none), a few removed.
            for _ in 0..rng.below(30) {
                let site = Site { x: rng.below(u64::from(width)) as u32, y: rng.below(3) as u32, z: rng.below(u64::from(depth)) as u32 };
                if let Err(i) = ground.binary_search_by_key(&site, |g| g.site) {
                    ground.insert(i, Ground::new(site, 0.0));
                }
            }
            for _ in 0..rng.below(8) {
                if !ground.is_empty() {
                    ground.remove(rng.below(ground.len() as u64) as usize);
                }
            }
        }
        assert!(selected > 200, "case {ci}: not vacuous ({selected})");
    }
}

// ----------------------------------------------------------- real plant steps on a small plain

const E: u32 = 8;
const SLICES: u32 = 4;
const TILE: u32 = 4;
const SURFACE: u32 = 2;

fn plain(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 10, depth, voxel_m: 0.125, seed: 5, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.8 * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A keyed mix of species and sizes on about two columns in three, some faces with a second
/// plant beneath, stepping in `SLICES` slices of `TILE`-column tiles on a clock of `E` ticks.
fn grove(world: &World, seed: u64) -> Flora {
    // Fast donors (as `tests/it/small_plant_births.rs` sets them): packages are funded and
    // dropped within a clock, so the steps germinate as well as kill.
    let mut config = FloraConfig::for_voxel_size(0.125).drop_seeds_checked_each_tick();
    (config.step_every, config.plant_slices, config.plant_slice_tile) = (E, SLICES, TILE);
    for s in Species::ALL {
        config.species_mut(s).propagule_rate = 3.0;
        config.species_mut(s).reserve_cap = 40.0;
    }
    let mut flora = Flora::new(config);
    let c = world.config().clone();
    let mut rng = Rng(seed);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            if rng.below(3) == 0 {
                continue;
            }
            let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            flora.apply(world, Command::Seed { x, z, species, wood });
            if rng.below(4) == 0 {
                let under = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
                let sc = flora.config().species(under).clone();
                let site = Site { x: x as u32, y: SURFACE, z };
                flora.apply(world, Command::SeedBeneath { site, species: under, wood: sc.alive_min * 1.5 });
            }
        }
    }
    flora
}

/// Tick `t`'s outside edits, the same for every arm given the same `rng`: from the first clock
/// on, a flooded 2×2 patch every third tick (its stands drown on their slices' steps); every
/// fifth tick a cleared column and a seeded one (commands: refreshes with no edit log); litter
/// and seeds on random faces (new ground entries, and germination).
fn churn(t: u64, world: &mut World, floras: &mut [&mut Flora], worlds: &mut [&mut World], rng: &mut Rng) {
    let c = world.config().clone();
    let col = |rng: &mut Rng| (rng.below(u64::from(c.width)) as i64, rng.below(u64::from(c.depth)) as u32);
    if t >= u64::from(E) && t % 3 == 0 {
        let (x0, z0) = col(rng);
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, z) = ((x0 + dx).rem_euclid(i64::from(c.width)), (z0 + dz) % c.depth);
            for y in 3..=9 {
                let cmd = WorldCommand::AddWater { x, y, z, volume_m3: c.voxel_volume() };
                world.apply(cmd.clone());
                for w in worlds.iter_mut() {
                    w.apply(cmd.clone());
                }
            }
        }
    }
    if t % 5 == 0 {
        let (cx, cz) = col(rng);
        let (sx, sz) = col(rng);
        let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
        let wood = floras[0].config().species(species).wood_max * 0.5;
        let (lx, lz) = col(rng);
        let litter = Deposit { kind: DepositKind::Litter, organic: 1e-3, mineral: 1e-5, energy: 1e-2 };
        // Seed packages worth three germinations each, on the cleared face and four others.
        let mut seeds = vec![(cx, cz)];
        seeds.extend((0..4).map(|_| col(rng)));
        // Stand species only: a glowcap is a mycelium since MYC-SWITCH, and its spores never come up.
        let stands: Vec<Species> = Species::ALL.into_iter().filter(|&s| s != Species::Glowcap).collect();
        let seed_sp: Vec<Species> = seeds.iter().map(|_| stands[rng.below(stands.len() as u64) as usize]).collect();
        for (i, f) in floras.iter_mut().enumerate() {
            let w: &World = if i == 0 { &*world } else { &*worlds[i - 1] };
            // A 3 by 3 clearing, so the seeds on its centre face have room to come up under the
            // light rule (a seedling asks whether it can grow up; one cleared column in this
            // crowded plain stays shaded).
            for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
                let x = (cx + dx).rem_euclid(i64::from(c.width));
                let z = (i64::from(cz) + dz).rem_euclid(i64::from(c.depth)) as u32;
                f.apply(w, Command::Clear { x, z });
            }
            f.apply(w, Command::Seed { x: sx, z: sz, species, wood });
            f.deposit(Site { x: lx as u32, y: SURFACE, z: lz }, litter);
            for (&(x, z), &sp) in seeds.iter().zip(&seed_sp) {
                let sc = f.config().species(sp).clone();
                let organic = 3.0 * sc.alive_min / sc.propagule_split[0];
                f.deposit_seeds(Site { x: x as u32, y: SURFACE, z }, sp, organic, 0.02 * organic, organic * sc.energy_density);
            }
        }
    }
}

/// The reach index on every column after a real step, against the brute force.
fn check_index(flora: &Flora, world: &World, what: &str) {
    let wrap = world.config().wrap();
    let stands = flora.stands.to_vec();
    for z in 0..wrap.depth {
        for x in 0..wrap.width {
            assert_eq!(near(flora, wrap, x, z, what), brute(&flora.config, &stands, wrap, x, z), "{what}: column ({x}, {z})");
        }
    }
}

/// **Real plant steps** with drownings, germination, commands and deposits under way: after
/// every tick the reach index is the brute force on every column; the ground list stays in
/// strict `(x, y, z)` order (the ground pass's binary searches rely on it) and each slice's
/// ground entries are the filtered whole list, entries deposited after the slice map's tile
/// runs were made included; and the splices the step publishes (what the renderer's flora
/// change lists consume) turn the list before the step into the list after it, stand by stand.
#[test]
fn real_steps_keep_the_reach_index_the_ground_pass_and_the_published_splices_exact() {
    let mut world = plain(24, 10);
    let mut flora = grove(&world, 0x5EED);
    assert!(flora.stands.len() > 120, "fixture: a crowded plain ({})", flora.stands.len());
    let initial_map = SliceMap::new(SLICES, TILE, world.config().wrap());
    let mut rng = Rng(77);
    let (mut deaths, mut births, mut out_of_order, mut spliced, mut ground_new) = (0, 0, 0, 0, 0);
    for t in 0..5 * u64::from(E) {
        churn(t, &mut world, &mut [&mut flora], &mut [], &mut rng);
        let ground_before = flora.ground.len();
        let cursor = flora.view().touch_cursor();
        let before: Vec<u64> = flora.stands.iter().map(|s| s.id).collect();
        world.step();
        flora.step_clocked(&mut world, 1);
        let what = format!("tick {t}");
        let now: Vec<u64> = flora.stands.iter().map(|s| s.id).collect();
        deaths += before.iter().filter(|id| !now.contains(id)).count();
        births += now.iter().filter(|id| !before.contains(id)).count();
        ground_new += flora.ground.len().saturating_sub(ground_before);
        out_of_order += usize::from(!flora.reach_slots_dense());

        check_index(&flora, &world, &what);
        assert!(flora.ground.windows(2).all(|p| p[0].site < p[1].site), "{what}: the ground list is out of site order");
        let map = flora.spread_map.as_ref().unwrap_or(&initial_map);
        for k in 0..SLICES {
            let act = Active::slice(map.clone(), k);
            let want: Vec<u32> = (0..flora.ground.len()).filter(|&i| act.has(flora.ground[i].site)).map(|i| i as u32).collect();
            assert_eq!(flora.ground_slices.members(&act, &flora.ground), want, "{what}: slice {k}'s ground");
        }
        if let Some(since) = flora.view().touched_since(cursor)
            && let Some(splices) = since.splices
        {
            let replayed = splices.apply(&before, |_, r, out| out.extend_from_slice(&now[r]));
            assert_eq!(replayed, now, "{what}: the published splices do not turn the old list into the new");
            assert_eq!((splices.from_len as usize, splices.to_len as usize), (before.len(), now.len()), "{what}");
            spliced += 1;
        } else {
            assert_eq!(before, now, "{what}: the list changed with no splices published");
        }
    }
    // Not vacuous: the steps killed and germinated, slots were out of dense order when read,
    // splices were published, and deposits opened ground entries.
    assert!(deaths >= 5 && births >= 5, "deaths {deaths}, births {births}");
    assert!(out_of_order >= 5, "reads with slots out of dense order: {out_of_order}");
    assert!(spliced >= 5, "steps that published splices: {spliced}");
    assert!(ground_new >= 1, "no ground entry was opened");
}

/// **Save and load mid-clock** (the slots are a derived cache): a flora saved between two
/// slices' steps, while its slots are out of dense order, is loaded with dense slots and then
/// continues exactly as the unsaved one, stands, ground and reach index alike, through two
/// clocks of the same outside edits.
#[test]
fn a_flora_loaded_mid_clock_with_other_slots_continues_as_the_unsaved_one() {
    let mut world = plain(24, 10);
    let mut flora = grove(&world, 0xC10C);
    let mut rng = Rng(91);
    let mut t = 0u64;
    // Run until a mid-clock tick finds the slots out of dense order.
    loop {
        churn(t, &mut world, &mut [&mut flora], &mut [], &mut rng);
        world.step();
        flora.step_clocked(&mut world, 1);
        t += 1;
        if t % u64::from(E) != 0 && t >= 2 * u64::from(E) && !flora.reach_slots_dense() {
            break;
        }
        assert!(t < 8 * u64::from(E), "fixture: the slots never left dense order");
    }
    let bytes = crate::snapshot::encode(&flora);
    let mut world2 = world.clone();
    let mut loaded = crate::snapshot::decode_in_world(&bytes, &world2).expect("round trip");
    assert!(loaded.reach_slots_dense(), "fixture: a load builds the slots densely");
    check_index(&loaded, &world2, "loaded");
    let mut changed = 0;
    for _ in 0..2 * E {
        let what = format!("tick {t} after the load");
        let before = flora.stands.len();
        churn(t, &mut world, &mut [&mut flora, &mut loaded], &mut [&mut world2], &mut rng);
        world.step();
        world2.step();
        flora.step_clocked(&mut world, 1);
        loaded.step_clocked(&mut world2, 1);
        changed += usize::from(flora.stands.len() != before);
        assert!(flora.stands == loaded.stands, "{what}: the stands differ");
        assert!(flora.ground == loaded.ground, "{what}: the ground differs");
        check_index(&loaded, &world2, &what);
        check_index(&flora, &world, &what);
        t += 1;
    }
    assert!(changed >= 2, "not vacuous: the list changed after the load ({changed} ticks)");
}
