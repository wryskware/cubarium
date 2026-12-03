//! MARKS-INDEP: the independent pass's checks of the film marks' schedule ([`step_film`]).
//!
//! The law (the package's brief): for the same sequence of world versions the mark pass draws
//! what main's walk drew, bit for bit. Two oracles, after every version:
//!
//! - **main's walk**: a second change-only [`Stands`] behind [`Stands::set_film_every`]. By
//!   reading (`git show 204fa24ed:crates/cubarium/src/voxel/stand_delta.rs`) it is main's walk
//!   but for its searches, which go through the new `seek` from index 0 instead of
//!   `binary_search_by_key`; so it shares `seek` and `eased` with the code under test, and is
//!   held to it byte for byte (dirty, stamped, styles, grid, drawn strengths as bits);
//! - **a fresh reading**: a third [`Stands`] given no journal at all, so every version runs the
//!   whole pass ([`marks`]: every ground site's marks against the last, every drawn strength
//!   eased by `ease_film`'s merge toward the stock it reads now). It shares neither the
//!   journal, the forward searches nor `eased`. With a journal that lists every site the
//!   test moved, main's walk draws what it draws; the style indices may differ (they are
//!   handed out in another order), so it is held to the drawn strengths as bits and, per grid
//!   cell, the part's kind and its style's colours.
//!
//! Hand-worked cases beside them: the easing `d + (t − d)·k`, `k = 1 − e^(−dt/τ)`, stepped
//! once a version (the arithmetic `ease_film` documents), with the level change, the drop under
//! half a level and the settle at the target on chosen versions. Fixed seeds; the world, the
//! ground and every journal are built here; nothing is copied from the code's output.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Ground, SeedCohort, Species};
use std::time::{Duration, Instant};

/// Soil rows 0..=2 on a `w × 8 × d` world: ground sites at `y = 2`, marks at `y = 3`.
fn world(w: u32, d: u32) -> World {
    let mut world = World::empty(Config { width: w, height: 8, depth: d, ..Config::default() });
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 0..=2 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn marks_pass(every: bool) -> Stands {
    let mut s = Stands::empty(0, 0, 0);
    s.set_marks_only(true);
    s.set_incremental(true);
    s.set_film_every(every);
    s
}

/// splitmix64: every failure replays from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The ground the test moves, the journal it writes, the clock, and the three passes.
struct Rig {
    world: World,
    flora: Flora,
    cfg: FloraConfig,
    ground: Vec<Ground>,
    tick: u64,
    journal: Vec<Site>,
    t0: Instant,
    now_s: f64,
    /// The schedule under test, main's walk, the fresh reading.
    new: Stands,
    main: Stands,
    fresh: Stands,
    versions: usize,
    /// Whether the fresh reading is an oracle still (false once a change no journal lists has
    /// moved a settled mark's target: main's walk never revisits it).
    fresh_ok: bool,
}

impl Rig {
    fn new(w: u32, d: u32) -> Rig {
        // A seed mark lasts 10 ticks after its landing (a short window, so expiries fall due
        // inside the runs).
        let cfg = FloraConfig { seed_mark_recent_s: 0.5, ..FloraConfig::default() };
        Rig {
            world: world(w, d),
            flora: Flora::new(cfg.clone()),
            cfg,
            ground: Vec::new(),
            tick: 1,
            journal: Vec::new(),
            t0: Instant::now(),
            now_s: 0.0,
            new: marks_pass(false),
            main: marks_pass(true),
            fresh: marks_pass(false),
            versions: 0,
            fresh_ok: true,
        }
    }

    fn capacity(&self) -> f64 {
        self.cfg.film_capacity_per_m2 * self.cfg.voxel_m * self.cfg.voxel_m
    }

    /// The entry at `at` (made if missing), listed.
    fn entry(&mut self, at: Site) -> &mut Ground {
        let i = match self.ground.binary_search_by_key(&at, |g| g.site) {
            Ok(i) => i,
            Err(i) => {
                self.ground.insert(i, Ground::new(at, 0.1));
                i
            }
        };
        self.journal.push(at);
        &mut self.ground[i]
    }

    /// Film at `strength` of the capacity (any value: past 1 draws at 1).
    fn film(&mut self, at: Site, strength: f64) {
        let film = strength * self.capacity();
        self.entry(at).film = film;
    }

    /// The entry gone, listed.
    fn drop_entry(&mut self, at: Site) {
        if let Ok(i) = self.ground.binary_search_by_key(&at, |g| g.site) {
            self.ground.remove(i);
        }
        self.journal.push(at);
    }

    /// A seed landing now: its mark shows for `seed_mark_recent_s`, then goes with no journal.
    fn land_seed(&mut self, at: Site, species: Species) {
        let tick = self.tick;
        let g = self.entry(at);
        g.seeds = vec![SeedCohort { species, organic: 0.01, mineral: 0.0, bin_start_tick: 0 }];
        g.last_landing = Some((species, tick));
    }

    /// One version: `dt` seconds of frame clock, `journal` as the consumer is handed it
    /// (`None`: no journal, as after a load). The fresh reading never has one.
    fn version_with(&mut self, dt: f64, journal: Option<Vec<Site>>, what: &str) {
        self.now_s += dt;
        let at = self.t0 + Duration::from_secs_f64(self.now_s);
        let fv = FloraView { ground: &self.ground, tick: self.tick, config: &self.cfg, ..self.flora.view() };
        let view = self.world.view();
        for (s, sites) in [(&mut self.new, journal.as_deref()), (&mut self.main, journal.as_deref()), (&mut self.fresh, None)] {
            s.set_film_now(Some(at));
            s.rebuild_marks(&view, fv, sites);
        }
        self.versions += 1;
        agree(self, &format!("version {} ({what})", self.versions));
    }

    /// [`Rig::version_with`] with the journal the test wrote since the last version, as
    /// written (unsorted, a site as often as it was moved).
    fn version(&mut self, dt: f64, what: &str) {
        let journal = std::mem::take(&mut self.journal);
        self.version_with(dt, Some(journal), what);
    }

    fn drawn(&self, at: Site) -> Option<f32> {
        self.new.film_drawn.iter().find(|p| p.0 == at).map(|p| p.1)
    }

    /// The part drawn over `at`.
    fn part_over(&self, at: Site) -> Part {
        self.new.at(i64::from(at.x), i64::from(at.y) + 1, at.z)
    }

    /// The film level drawn over `at` (by its style's colours), if a film mark is there.
    fn level_over(&self, at: Site) -> Option<u8> {
        let p = self.part_over(at);
        matches!(p, Part::Film(_)).then(|| {
            let st = self.new.style(p).expect("a film mark has a style");
            (0..=FILM_LEVELS as u8).find(|&l| film_style(f32::from(l) / FILM_LEVELS) == st).expect("a film level's style")
        })
    }
}

fn bits(s: &Stands) -> Vec<(Site, u32)> {
    s.film_drawn.iter().map(|&(site, d)| (site, d.to_bits())).collect()
}

/// Per grid cell: the part's kind and its style's colours (the picture, whatever the indices).
fn picture(s: &Stands, i: usize) -> (std::mem::Discriminant<Part>, Option<Style>) {
    let p = s.grid.get(i);
    (std::mem::discriminant(&p), s.style(p))
}

/// The schedule is main's walk byte for byte, and draws what a fresh reading draws.
fn agree(r: &Rig, what: &str) {
    let (a, b, f) = (&r.new, &r.main, &r.fresh);
    assert_eq!(bits(a), bits(b), "{what}: the drawn film strengths against main's walk");
    assert_eq!(a.dirty(), b.dirty(), "{what}: the dirty cells against main's walk");
    assert_eq!(a.stamped, b.stamped, "{what}: the stamped cells against main's walk");
    assert_eq!(a.styles, b.styles, "{what}: the styles against main's walk");
    let n = (a.width * a.height * a.depth) as usize;
    assert_eq!((a.width, a.height, a.depth), (f.width, f.height, f.depth), "{what}: the grid's size");
    for i in 0..n {
        assert_eq!(a.grid.get(i), b.grid.get(i), "{what}: grid cell {i} ({:?}) against main's walk", a.xyz(i as u32));
    }
    if !r.fresh_ok {
        return;
    }
    assert_eq!(bits(a), bits(f), "{what}: the drawn film strengths against a fresh reading");
    for i in 0..n {
        assert_eq!(picture(a, i), picture(f, i), "{what}: grid cell {i} ({:?}) against a fresh reading", a.xyz(i as u32));
    }
}

/// The film clock's step between two versions `dt` apart at `now_s`, as the pass reads it
/// (the frame clock's instants, to the nanosecond), and its `k = 1 − e^(−dt/τ)`.
fn k_of(r: &Rig, dt: f64) -> f32 {
    let then = r.t0 + Duration::from_secs_f64(r.now_s);
    let now = r.t0 + Duration::from_secs_f64(r.now_s + dt);
    let dt = now.duration_since(then).as_secs_f32();
    1.0 - (-dt / FILM_FADE_S).exp()
}

/// **A seeded run of 700 versions** over a 24 × 4 plot: film set to any strength (on a level
/// boundary, 0 and past the capacity too), dried (the stock 0, the entry gone), litter, logs and
/// carrion beside it, seed landings on film sites whose marks then expire with no journal,
/// journals unsorted with repeats and sites that hold nothing, versions folding several ticks,
/// film steps of 0, a tenth of a microsecond, uneven, and `k = 1`, terrain flipped over a mark
/// and back, config changes no journal lists (one reverted before the next version), a load (no
/// journal) and a reset. After every version the three passes agree ([`agree`]); at the end a
/// pass attached now (its first rebuild) draws what the one that ran all along draws.
#[test]
fn the_schedule_is_mains_walk_and_a_fresh_reading_over_a_seeded_run() {
    let (w, d) = (24u32, 4u32);
    let mut r = Rig::new(w, d);
    let mut rng = Rng(0x5eed_0f_f11e);
    for x in 0..10 {
        for z in 0..d {
            let s = rng.unit();
            r.film(site(x, z), s);
        }
    }
    r.tick += 1;
    r.version(0.05, "install");
    let steps = [0.05, 0.0, 1e-7, 0.05, 0.13, 0.4, 0.05, 2.0, 0.07, 0.05, 0.011];
    let boundaries: Vec<f64> = (0..8).map(|l| (f64::from(l) + 0.5) / 8.0).collect();
    let (mut easing_versions, mut seeded_on_film, mut film_dirty) = (0usize, 0usize, 0usize);
    for v in 0..700usize {
        let ticks = if v % 9 == 4 { 2 + rng.below(3) } else { 1 };
        for _ in 0..ticks {
            for _ in 0..rng.below(4) {
                let at = site(rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
                let s = match rng.below(10) {
                    0 => boundaries[rng.below(8) as usize],
                    1 => 1.7,
                    2 => 1e-12,
                    // A stock whose target rounds to 0 in f32.
                    3 => 1e-50,
                    _ => rng.unit(),
                };
                r.film(at, s);
            }
            if rng.below(4) == 0 {
                let at = site(rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
                if rng.below(2) == 0 {
                    r.film(at, 0.0);
                } else {
                    r.drop_entry(at);
                }
            }
            if rng.below(5) == 0 {
                let at = site(rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
                let on = if rng.below(2) == 0 { 0.3 } else { 0.0 };
                match rng.below(3) {
                    0 => r.entry(at).litter = on,
                    1 => r.entry(at).dead_wood = on,
                    _ => r.entry(at).carrion = on,
                }
            }
            // A seed landing, mostly on a site with film (a moving mark there is visited by
            // main's walk every version; its expiry is the only thing that lists it again).
            if rng.below(3) == 0 {
                let film_sites: Vec<Site> = r.ground.iter().filter(|g| g.film > 0.0).map(|g| g.site).collect();
                if !film_sites.is_empty() {
                    let at = film_sites[rng.below(film_sites.len() as u64) as usize];
                    let sp = Species::ALL[rng.below(3) as usize];
                    r.land_seed(at, sp);
                    seeded_on_film += 1;
                }
            }
            r.tick += 1;
        }
        // The journal as a consumer may be handed it: unsorted, sites repeated, and sites
        // where nothing is.
        let mut journal = std::mem::take(&mut r.journal);
        if rng.below(3) == 0 {
            journal.push(site(rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32));
        }
        if let Some(&first) = journal.first() {
            journal.push(first);
        }
        for i in (1..journal.len()).rev() {
            journal.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let dt = steps[v % steps.len()] * ticks as f64;
        let dt = if v % 101 == 77 { 30.0 } else { dt };
        match v {
            150 | 151 => {
                let solid = v == 150;
                let material = if solid { Material::Soil } else { Material::Air };
                r.film(site(3, 1), 0.8);
                journal.push(site(3, 1));
                r.world.apply(VoxelCommand::SetMaterial { x: 3, y: 3, z: 1, material });
                for s in [&mut r.new, &mut r.main, &mut r.fresh] {
                    s.terrain_flipped([(3, 3, 1)]);
                }
                r.version_with(dt, Some(journal), "a terrain edit over a mark");
            }
            250 => {
                // The flora config moved: the description is whole (`Whole::Config`).
                r.cfg.film_capacity_per_m2 *= 1.25;
                r.version_with(dt, None, "a config change (a whole description)");
            }
            260 => {
                // Changed and changed back between two versions: nothing moved.
                r.cfg.film_capacity_per_m2 *= 2.0;
                r.cfg.film_capacity_per_m2 /= 2.0;
                r.version_with(dt, Some(journal), "a config change reverted");
            }
            350 => r.version_with(dt, None, "a load (no journal)"),
            450 => {
                for s in [&mut r.new, &mut r.main, &mut r.fresh] {
                    s.reset_incremental();
                }
                r.version_with(dt, Some(journal), "a reset");
            }
            _ => r.version_with(dt, Some(journal), "a version"),
        }
        if r.new.inc.as_ref().is_some_and(|i| !i.film_easing.is_empty()) {
            easing_versions += 1;
        }
        film_dirty += r.new.dirty().len();
    }
    assert!(easing_versions > 500, "fixture: marks were easing on {easing_versions} versions");
    assert!(seeded_on_film > 100, "fixture: {seeded_on_film} seed landings on film sites");
    assert!(film_dirty > 1000, "fixture: {film_dirty} dirty cells over the run");

    // A pass attached now draws, on a step of `k = 1`, what the one that ran 700 versions draws.
    let mut late = marks_pass(false);
    r.tick += 1;
    r.now_s += 30.0;
    let at = r.t0 + Duration::from_secs_f64(r.now_s);
    let fv = FloraView { ground: &r.ground, tick: r.tick, config: &r.cfg, ..r.flora.view() };
    let view = r.world.view();
    for s in [&mut r.new, &mut late] {
        s.set_film_now(Some(at));
        s.rebuild_marks(&view, fv, Some(&[]));
    }
    assert_eq!(bits(&r.new), bits(&late), "a pass attached late: the drawn strengths");
    for i in 0..(w * 8 * d) as usize {
        assert_eq!(picture(&r.new, i), picture(&late, i), "a pass attached late: grid cell {i}");
    }
}

/// **The hand-over between the pass and the walk, by hand.** One mark eased from 0.9 toward
/// 0.1 by `d ← d + (t − d)·k` once a version. On the version its level first changes the
/// journal lists it too (a litter change: the target holds), and later its level changes on a
/// version that also moves its target; it then settles exactly at a target (`k = 1`), stays
/// unlisted, eases again, dries, and dims by `d ← d·(1 − k)` until, on the version that takes
/// it under half a level, it is dropped and its cell empties. Every version the drawn strength
/// is the hand-stepped one to the bit and the cell shows its level; the three passes agree.
#[test]
fn a_mark_is_stepped_once_a_version_across_the_hand_over() {
    let mut r = Rig::new(8, 2);
    let a = site(5, 1);
    // A neighbour easing beside it, never listed after the install (the pass steps it alone).
    let b = site(6, 1);
    r.film(a, 0.9);
    r.film(b, 0.05);
    r.tick += 1;
    r.version(0.05, "install");
    let target = |r: &Rig| (r.ground.iter().find(|g| g.site == a).unwrap().film / r.capacity()).clamp(0.0, 1.0) as f32;
    let t0 = target(&r);
    assert_eq!(r.drawn(a), Some(t0), "the first rebuild draws the stock");
    r.film(a, 0.1);
    r.film(b, 0.95);
    r.tick += 1;
    let mut want = t0;
    let mut level = film_level(want);
    let dts = [0.05, 0.07, 0.0, 0.05, 1e-7, 0.13, 0.05];
    let (mut listed_on_change, mut moved_on_change) = (false, false);
    let mut v = 0usize;
    // Easing down toward 0.1, through levels 7..1.
    while film_level(want) > film_level(target(&r)) || v < 3 {
        let dt = dts[v % dts.len()];
        let k = k_of(&r, dt);
        let t = target(&r);
        let next = want + (t - want) * k;
        if film_level(next) != level && !listed_on_change {
            // The level changes this version: list the site too, the target unmoved
            // (litter under the 0.005 draw threshold so the mark stays invisible).
            r.entry(a).litter = 0.001;
            listed_on_change = true;
        } else if film_level(next) != level && listed_on_change && !moved_on_change {
            // The level changes this version and the target moves with it: the walk eases
            // toward the new target.
            r.film(a, 0.2);
            moved_on_change = true;
            let t = target(&r);
            want += (t - want) * k;
            r.version(dt, "a level change with the target moved");
            assert_eq!(r.drawn(a).map(f32::to_bits), Some(want.to_bits()), "version {v}: eased toward the new target");
            level = film_level(want);
            v += 1;
            continue;
        }
        want = next;
        r.version(dt, "easing");
        assert_eq!(r.drawn(a).map(f32::to_bits), Some(want.to_bits()), "version {v}: stepped once ({want} wanted, {:?} drawn)", r.drawn(a));
        assert_eq!(r.level_over(a), Some(film_level(want)), "version {v}: the cell shows the level");
        level = film_level(want);
        v += 1;
        assert!(v < 400, "fixture: the mark reaches its target's level");
    }
    assert!(listed_on_change && moved_on_change, "fixture: both hand-overs happened");
    // Settles exactly at its target on a step of `k = 1`, then stays there unlisted.
    let t = target(&r);
    r.version(30.0, "a step of k = 1");
    assert_eq!(r.drawn(a).map(f32::to_bits), Some(t.to_bits()), "k = 1 lands on the target");
    for _ in 0..5 {
        r.version(0.05, "settled, unlisted");
        assert_eq!(r.drawn(a).map(f32::to_bits), Some(t.to_bits()), "a settled mark stays at its target");
    }
    // Moves again when its target moves.
    r.film(a, 0.6);
    let t = target(&r);
    let mut want = r.drawn(a).unwrap();
    for i in 0..4 {
        let k = k_of(&r, 0.05);
        want += (t - want) * k;
        r.version(0.05, "easing again");
        assert_eq!(r.drawn(a).map(f32::to_bits), Some(want.to_bits()), "easing again, version {i}");
    }
    // Dries (listed once), then dims unlisted until it drops under half a level.
    r.film(a, 0.0);
    let mut dims = 0usize;
    loop {
        let dt = [0.3, 0.05, 0.0, 0.2][dims % 4];
        let k = k_of(&r, dt);
        let next = want * (1.0 - k);
        r.version(dt, "dimming");
        dims += 1;
        if next * FILM_LEVELS >= 0.5 {
            want = next;
            assert_eq!(r.drawn(a).map(f32::to_bits), Some(want.to_bits()), "dimming {dims}: dimmed by 1 − k");
            assert_eq!(r.level_over(a), Some(film_level(want)), "dimming {dims}: the cell shows the level");
        } else {
            assert_eq!(r.drawn(a), None, "dimming {dims}: dropped on the version it falls under half a level");
            assert_eq!(r.part_over(a), Part::None, "dimming {dims}: its cell empties that version");
            break;
        }
        assert!(dims < 200, "fixture: the mark dims out");
    }
}

/// **The lists:** on one version, with a step large enough that every moving mark changes
/// level (so the pass sends them all to the walk between the journal's sites), new marks are
/// put in between them, the first and last sites of the grid dry, ground marks come and go
/// beside them, and the journal arrives unsorted with repeats and empty sites; then a single
/// mark, and a world with no ground at all under a journal of empty sites. The three passes
/// agree after every version.
#[test]
fn inserts_and_removals_between_moving_marks_in_one_walk() {
    let (w, d) = (16u32, 2u32);
    let mut r = Rig::new(w, d);
    for x in (0..w).step_by(2) {
        r.film(site(x, 0), 0.9);
    }
    r.film(site(w - 1, d - 1), 0.9);
    r.film(site(0, 0), 0.9);
    r.tick += 1;
    r.version(0.05, "install");
    for x in (0..w).step_by(2) {
        r.film(site(x, 0), 0.1);
    }
    r.tick += 1;
    r.version(0.05, "every mark easing");
    r.version(0.05, "easing, unlisted");
    // One walk: inserts between the moving marks, the first and last sites dried, litter and a
    // log put down and taken up, the journal reversed with repeats and empty sites.
    for x in (1..w).step_by(2) {
        r.film(site(x, 0), 0.7);
    }
    r.drop_entry(site(0, 0));
    r.film(site(w - 1, d - 1), 0.0);
    r.entry(site(4, 0)).litter = 0.3;
    r.entry(site(5, 1)).dead_wood = 0.3;
    r.tick += 1;
    let mut journal = std::mem::take(&mut r.journal);
    journal.reverse();
    journal.extend([site(3, 1), site(3, 1), site(5, 0)]);
    r.version_with(0.7, Some(journal), "inserts and removals among moving marks");
    for i in 0..30 {
        if i == 3 {
            r.entry(site(4, 0)).litter = 0.0;
            r.drop_entry(site(5, 1));
        }
        r.tick += 1;
        r.version([0.05, 0.4, 0.0][i % 3], "after");
    }
    // A single mark, alone.
    let mut one = Rig::new(4, 1);
    one.film(site(3, 0), 0.5);
    one.tick += 1;
    one.version(0.05, "one mark");
    one.film(site(3, 0), 1.0);
    for i in 0..20 {
        one.version(0.05, &format!("one mark easing {i}"));
    }
    // No ground at all, a journal of empty sites.
    let mut none = Rig::new(4, 1);
    none.version_with(0.05, Some(vec![site(0, 0), site(3, 0), site(0, 0)]), "no ground");
    none.version_with(0.05, Some(Vec::new()), "no ground, no journal");
    assert!(none.new.film_drawn.is_empty() && none.new.stamped.is_empty());
}

/// **A config change handed a journal** (the defence: the encoder's description is whole for
/// one, so only a direct caller hands one): every moving mark is visited with its new target
/// and the schedule stays main's walk, byte for byte, while the marks ease on. (A fresh reading
/// is no oracle here: main never revisits a settled mark the config moved.)
#[test]
fn a_config_change_with_a_journal_is_mains_walk() {
    let mut r = Rig::new(12, 2);
    let mut rng = Rng(5);
    for x in 0..12 {
        for z in 0..2 {
            r.film(site(x, z), rng.unit());
        }
    }
    r.tick += 1;
    r.version(0.05, "install");
    for x in 0..6 {
        r.film(site(x, 0), rng.unit());
    }
    r.tick += 1;
    r.version(0.05, "half the marks easing");
    r.fresh_ok = false;
    r.cfg.film_capacity_per_m2 *= 0.6;
    r.film(site(3, 1), 0.4);
    r.version(0.05, "a config change with a journal");
    for v in 0..40 {
        if v == 10 {
            r.cfg.film_capacity_per_m2 *= 1.5;
        }
        r.version([0.05, 0.0, 0.3][v % 3], "after the config change");
    }
}

/// **The caches across a resize, a reset and the switch's reset**: the world changes size
/// mid-run (the pass starts again from nothing) and later the change-only state resets, while
/// marks ease; after each the three passes agree, and the reference keeps walking as main did
/// (it is still main's walk after both: its film marks are not in the schedule's list).
#[test]
fn a_resize_and_a_reset_mid_easing() {
    let mut r = Rig::new(12, 3);
    let mut rng = Rng(77);
    for x in 0..12 {
        for z in 0..3 {
            r.film(site(x, z), rng.unit());
        }
    }
    r.tick += 1;
    r.version(0.05, "install");
    for v in 0..60usize {
        for _ in 0..3 {
            let at = site(rng.below(12) as u32, rng.below(3) as u32);
            r.film(at, rng.unit());
        }
        r.tick += 1;
        if v == 20 {
            // The world grows: the ground keeps its entries (all inside the new size).
            r.world = world(20, 4);
            r.version(0.05, "a resize");
        } else if v == 40 {
            for s in [&mut r.new, &mut r.main, &mut r.fresh] {
                s.reset_incremental();
            }
            r.version(0.05, "a reset");
        } else {
            r.version([0.05, 0.13][v % 2], "easing");
        }
        let main_inc = r.main.inc.as_ref().unwrap();
        assert!(main_inc.film_every && main_inc.film_easing.is_empty(), "version {v}: the reference still walks as main did");
    }
}
