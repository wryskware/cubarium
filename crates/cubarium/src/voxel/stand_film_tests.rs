//! MARKS-TESTS: the mark pass's film marks, stepped in one pass ([`step_film`]), against main's
//! walk (every moving film mark through the per-site walk every rebuild, kept as the reference
//! behind [`Stands::set_film_every`]).
//!
//! The law (the brief): for the same sequence of world versions the mark pass's output is
//! main's, bit for bit. Oracle: two mark-only change-only [`Stands`] fed the same versions, one
//! walking as main did; after every version their grids, stamped lists, dirty lists, style
//! tables and drawn film strengths (as bits) are equal. The versions come from a small
//! hand-built world whose ground the test moves itself (a seeded generator, fixed here), with
//! the journal of each version the sites it moved: film spreading onto new sites, easing in
//! and out, drying (film gone, the entry gone), flooding (many sites at once), litter beside
//! film, versions skipped (the journal of several ticks at once, the clock moved by all of
//! them), film steps of every size (0, tiny, ordinary, one of `k = 1`), a world load (no
//! journal: the whole pass), a terrain edit under a mark, a reset, and a config change no
//! journal lists. The film's time constant is a constant (`FILM_FADE_S`), so a very small or
//! very large one is a very large or very small step.
//!
//! Hand-worked checks beside the oracle: a step of 0 moves nothing; a step of `k = 1` draws
//! every mark at its target's level.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Ground};
use std::time::{Duration, Instant};

const W: u32 = 32;
const H: u32 = 8;
const D: u32 = 4;

/// Soil rows 0..=2: ground sites at y 2, marks at y 3.
fn world() -> World {
    let mut world = World::empty(Config { width: W, height: H, depth: D, ..Config::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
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

fn pass(every: bool) -> Stands {
    let mut s = Stands::empty(W, H, D);
    s.set_marks_only(true);
    s.set_incremental(true);
    s.set_film_every(every);
    s
}

/// A small fixed generator (xorshift), so every run sees the same versions.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The ground the test moves, the journal since the consumer's last version, and the clock.
struct Scene {
    world: World,
    flora: Flora,
    cfg: FloraConfig,
    ground: Vec<Ground>,
    tick: u64,
    journal: Vec<Site>,
    t0: Instant,
    now_s: f64,
    /// The main walk's pass and the one under test.
    main: Stands,
    new: Stands,
    versions: usize,
}

impl Scene {
    fn new() -> Scene {
        let cfg = FloraConfig::default();
        Scene {
            world: world(),
            flora: Flora::new(cfg.clone()),
            cfg,
            ground: Vec::new(),
            tick: 1,
            journal: Vec::new(),
            t0: Instant::now(),
            now_s: 0.0,
            main: pass(true),
            new: pass(false),
            versions: 0,
        }
    }

    /// The film stock that draws at `strength` under the current config.
    fn film_for(&self, strength: f64) -> f64 {
        strength * self.cfg.film_capacity_per_m2 * self.cfg.voxel_m * self.cfg.voxel_m
    }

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

    fn set_film(&mut self, at: Site, strength: f64) {
        let film = self.film_for(strength);
        self.entry(at).film = film;
    }

    /// Film gone and the entry with it.
    fn dry(&mut self, at: Site) {
        if let Ok(i) = self.ground.binary_search_by_key(&at, |g| g.site) {
            self.ground.remove(i);
            self.journal.push(at);
        }
    }

    /// One sim tick (the ground already moved by the caller).
    fn tick(&mut self) {
        self.tick += 1;
    }

    /// The consumer's version: `dt` seconds of frame clock since its last one, the journal
    /// since then (`None`: the whole pass, as after a load).
    fn version(&mut self, dt: f64, whole: bool, what: &str) {
        self.now_s += dt;
        let mut sites = std::mem::take(&mut self.journal);
        sites.sort_unstable();
        sites.dedup();
        let fv = FloraView { ground: &self.ground, tick: self.tick, config: &self.cfg, ..self.flora.view() };
        let at = self.t0 + Duration::from_secs_f64(self.now_s);
        for s in [&mut self.main, &mut self.new] {
            s.set_film_now(Some(at));
            s.rebuild_marks(&self.world.view(), fv, (!whole).then_some(&sites[..]), None);
        }
        self.versions += 1;
        same(&self.main, &self.new, &format!("version {} ({what})", self.versions));
    }
}

/// Everything a packet is made of: the grid, its stamped and dirty lists, the styles; and the
/// drawn film strengths, as bits.
fn same(a: &Stands, b: &Stands, what: &str) {
    assert_eq!(a.dirty(), b.dirty(), "{what}: the dirty cells");
    assert_eq!(a.stamped, b.stamped, "{what}: the stamped cells");
    assert_eq!(a.styles, b.styles, "{what}: the styles");
    for i in 0..(W * H * D) as usize {
        assert_eq!(a.grid.get(i), b.grid.get(i), "{what}: grid cell {i}");
    }
    let bits = |s: &Stands| s.film_drawn.iter().map(|&(site, d)| (site, d.to_bits())).collect::<Vec<_>>();
    assert_eq!(bits(a), bits(b), "{what}: the drawn film strengths");
}

/// Film marks spread, ease in and out, dry, flood and come back beside litter, through
/// versions of every step size, skipped versions, a load, a terrain edit, a reset and a config
/// change: main's walk and the pass draw the same every version.
#[test]
fn the_pass_draws_as_mains_walk_every_version() {
    let mut sc = Scene::new();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // The install: a patch of film, drawn whole.
    for x in 0..12 {
        for z in 0..D {
            sc.set_film(site(x, z), 0.1 + 0.8 * rng.unit());
        }
    }
    sc.tick();
    sc.version(0.05, true, "install");
    let steps = [0.05, 0.05, 0.0, 1e-4, 0.1, 0.03, 0.4, 0.05, 2.0, 0.05];
    let mut level_changes = 0usize;
    for v in 0..900usize {
        // Ticks this version folds (a skipped version reads two or more).
        let ticks = if v % 7 == 3 { 2 + rng.below(3) } else { 1 };
        for _ in 0..ticks {
            // Spread: film onto a new site beside the patch; growth and grazing on old ones.
            for _ in 0..rng.below(4) {
                let at = site(rng.below(u64::from(W)) as u32, rng.below(u64::from(D)) as u32);
                let strength = rng.unit();
                sc.set_film(at, strength);
            }
            // Drying: a site's film gone.
            if rng.below(5) == 0 {
                let at = site(rng.below(u64::from(W)) as u32, rng.below(u64::from(D)) as u32);
                sc.dry(at);
            }
            // Litter beside the film (a ground mark in the same walk).
            if rng.below(6) == 0 {
                let at = site(rng.below(u64::from(W)) as u32, rng.below(u64::from(D)) as u32);
                let litter = if rng.below(2) == 0 { 0.2 } else { 0.0 };
                sc.entry(at).litter = litter;
            }
            // Flooding: a whole row of film at once.
            if v % 97 == 50 {
                let z = rng.below(u64::from(D)) as u32;
                for x in 0..W {
                    sc.set_film(site(x, z), 1.0);
                }
            }
            sc.tick();
        }
        let dt = steps[v % steps.len()] * ticks as f64;
        // A step of `k = 1` now and then (1 − e^(−30) rounds to 1 in f32).
        let dt = if v % 113 == 60 { 30.0 } else { dt };
        match v {
            // A world load: the whole pass.
            300 => sc.version(dt, true, "a load"),
            // An editor edit: a cell over a mark turns solid, then back.
            400 | 401 => {
                let at = site(3, 1);
                let solid = v == 400;
                let material = if solid { Material::Soil } else { Material::Air };
                sc.world.apply(VoxelCommand::SetMaterial { x: 3, y: 3, z: 1, material });
                for s in [&mut sc.main, &mut sc.new] {
                    s.terrain_flipped([(at.x, 3, at.z)]);
                }
                sc.version(dt, false, "a terrain edit");
            }
            // The terrain moved whole (a reset).
            500 => {
                for s in [&mut sc.main, &mut sc.new] {
                    s.reset_incremental();
                }
                sc.version(dt, false, "a reset");
            }
            // The film's capacity moves (a config change no journal lists): every target moves.
            600 => {
                sc.cfg.film_capacity_per_m2 *= 1.5;
                sc.version(dt, false, "a config change");
            }
            _ => sc.version(dt, false, "a version"),
        }
        level_changes += sc.new.dirty().len();
    }
    // The fixture moved the marks (not a run of empty versions).
    assert!(level_changes > 500, "fixture: {level_changes} dirty cells over the run");
    assert!(sc.new.film_drawn.len() > 20, "fixture: {} film marks drawn at the end", sc.new.film_drawn.len());
}

/// A mark whose target sits exactly on a level boundary (2.5 of 8 levels: it rounds up), eased
/// toward it from below and from above for many versions: the two walks agree on every
/// version, whichever side of the boundary the eased strength stops on.
#[test]
fn a_target_on_a_level_boundary() {
    let mut sc = Scene::new();
    let target = 2.5 / FILM_LEVELS as f64;
    let at = site(5, 2);
    sc.set_film(at, target);
    let fv_target = cubarium_session::view_state::film_strength(sc.film_for(target), &sc.cfg);
    assert_eq!(fv_target * FILM_LEVELS, 2.5, "fixture: the target sits on the boundary");
    sc.tick();
    sc.version(0.05, true, "install at the boundary");
    for (from, name) in [(0.05, "from below"), (0.95, "from above"), (0.0, "from nothing")] {
        // Away, then back toward the boundary.
        sc.set_film(at, from);
        sc.tick();
        sc.version(30.0, false, name);
        sc.set_film(at, target);
        sc.tick();
        for v in 0..600 {
            let dt = if v % 2 == 0 { 0.05 } else { 0.07 };
            sc.version(dt, false, name);
            sc.tick();
        }
    }
}

/// A step of 0 (two versions on one frame clock) moves no mark: nothing is dirty, every drawn
/// strength is as it was; a step of `k = 1` draws every mark at its target's level.
#[test]
fn a_step_of_nothing_and_a_step_of_one() {
    let mut sc = Scene::new();
    for x in 0..W {
        sc.set_film(site(x, 0), f64::from(x) / f64::from(W));
    }
    sc.tick();
    sc.version(0.05, true, "install");
    for x in 0..W {
        sc.set_film(site(x, 1), 1.0 - f64::from(x) / f64::from(W));
    }
    sc.tick();
    sc.version(0.05, false, "row 1 easing in");
    sc.version(0.05, false, "easing");
    let before = sc.new.film_drawn.clone();
    sc.version(0.0, false, "a step of 0");
    assert!(sc.new.dirty().is_empty(), "a step of 0 changed {} cells", sc.new.dirty().len());
    assert_eq!(sc.new.film_drawn, before, "a step of 0 moved a drawn strength");
    sc.version(30.0, false, "a step of 1");
    for g in sc.ground.iter().filter(|g| g.film > 0.0) {
        let want = film_level(cubarium_session::view_state::film_strength(g.film, &sc.cfg));
        let got = sc.new.film_drawn.iter().find(|p| p.0 == g.site).map(|p| film_level(p.1));
        assert_eq!(got, Some(want), "a step of 1: the mark at {:?} at its target's level", g.site);
    }
}

/// The walk's forward search for ground entries finds what a search from scratch finds, for
/// any ascending run of sites over any sorted ground list (sites present, absent, before the
/// first and past the last entry, repeated gaps of every size).
#[test]
fn the_forward_search_finds_what_a_binary_search_finds() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..200 {
        let n = rng.below(300) as u32;
        let mut ground: Vec<Ground> = (0..n)
            .filter(|_| rng.below(3) != 0)
            .map(|i| Ground::new(site(i * 3 % 97, i / 32), 0.1))
            .collect();
        ground.sort_by_key(|g| g.site);
        ground.dedup_by_key(|g| g.site);
        let mut queries: Vec<Site> = (0..rng.below(80)).map(|_| site(rng.below(110) as u32, rng.below(12) as u32)).collect();
        queries.sort_unstable();
        queries.dedup();
        let mut from = 0usize;
        for &q in &queries {
            let want = ground.binary_search_by_key(&q, |g| g.site).ok().map(|i| &ground[i] as *const Ground);
            let got = seek_ground(&ground, &mut from, q).map(|g| g as *const Ground);
            assert_eq!(got, want, "round {round}: site {q:?}");
        }
    }
}
