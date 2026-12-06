//! **ROCK-TESTS, exposed rock, independent pass** (2026-12-05). `[world.exposed_rock]`
//! (crests, ledges, scree, outcrops, each 0..1) and its finishing pass,
//! `cubarium_voxel::exposed_rock`. Requirements tested here:
//!
//! 1. A larger amount never bares fewer faces than a smaller one (each way alone, and all
//!    four together), on varied hand-built ground.
//! 2. The pass turns only a column's top run of soil to rock (the whole run), and changes
//!    the ground's height only by raised outcrop cores, one voxel; soil under a rock stratum
//!    and the floor under a roof keep their soil.
//! 3. It never bares lake beds or the shore band, nor a raised lake's bowl and rim; a
//!    raised outcrop core never sits in a channel.
//! 4. It works with the planned and staged generators and the terrarium, and it bares no
//!    face that water stands on in the world as founded.
//! 5. A world founded with the options on saves and reloads with the same settings.
//! 6. `--set world.exposed_rock.<way>=…` works on a config that does not name the table; a
//!    wildcard row (raised lakes) still refuses a missing parent; zeros write no key.
//!
//! Expectations come from those statements and the ground built here; no generated-world
//! count and no tuned number is pinned.

use cubarium_voxel::exposed_rock::{ExposedRock, expose, expose_in};
use cubarium_voxel::raised::RaisedLake;
use cubarium_voxel::{Config, Landform, Material, Terrarium, Topology, World};

const VM: f64 = 0.125;

/// splitmix64: the ground's own stream, so a failing case replays from its seed.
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
        self.next() % n
    }
}

fn config(topology: Topology, width: u32, height: u32, depth: u32) -> Config {
    Config { width, height, depth, voxel_m: VM, topology, ..Config::default() }
}

/// Varied ground: 4 x 4 blocks of heights 3..=20 voxels with a voxel of jitter (steps from
/// nothing to over 2 m, so crests, cliffs and plains all occur); bedrock at the foot, rock,
/// then a top run of 0..=3 soil; a quarter of columns hold a soil pocket under a rock
/// stratum; one in twelve carries a roof (a rock slab with soil on it) over an air gap, so
/// its first floor is a hall floor.
fn rough(c: &Config, seed: u64) -> Vec<Material> {
    let mut r = Rng(seed);
    let (w, h, d) = (c.width as i64, c.height as i64, c.depth as i64);
    let bw = (w + 3) / 4;
    let blocks: Vec<i64> = (0..bw * ((d + 3) / 4)).map(|_| 3 + r.below(18) as i64).collect();
    let mut m = vec![Material::Air; c.cells()];
    let mut set = |x: i64, y: i64, z: i64, v: Material| m[c.index(x, y as u32, z as u32)] = v;
    for z in 0..d {
        for x in 0..w {
            let t = (blocks[((z / 4) * bw + x / 4) as usize] + r.below(3) as i64 - 1).clamp(2, h - 12);
            let soil = r.below(4) as i64;
            set(x, 0, z, Material::Bedrock);
            for y in 1..=t {
                set(x, y, z, if y > t - soil { Material::Soil } else { Material::Rock });
            }
            if r.below(4) == 0 && t - soil - 2 >= 1 {
                set(x, t - soil - 2, z, Material::Soil);
            }
            if r.below(12) == 0 {
                for y in t + 4..=t + 5 {
                    set(x, y, z, Material::Rock);
                }
                for y in t + 6..=t + 6 + r.below(2) as i64 {
                    set(x, y, z, Material::Soil);
                }
            }
        }
    }
    m
}

fn top(c: &Config, m: &[Material], x: i64, z: u32) -> Option<u32> {
    (0..c.height).rev().find(|&y| m[c.index(x, y, z)].is_solid())
}

/// Columns whose skyline cell is rock.
fn bare(c: &Config, m: &[Material]) -> usize {
    let mut n = 0;
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            if top(c, m, x, z).is_some_and(|t| m[c.index(x, t, z)] == Material::Rock) {
                n += 1;
            }
        }
    }
    n
}

/// Requirement 2 on one pass: every cell that changed is soil in its column's top run that
/// became rock, or (with outcrops asked) the air cell just over the old skyline that became
/// rock; a column whose run changed at all changed all of it. Returns (columns bared,
/// cores raised) as `(x, z, old top)`.
fn only_top_runs(c: &Config, before: &[Material], after: &[Material], outcrops: bool, label: &str) -> (usize, Vec<(i64, u32, u32)>) {
    let (mut columns, mut raised) = (0, Vec::new());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            let Some(t) = top(c, before, x, z) else { continue };
            let run: Vec<u32> = (1..=t).rev().take_while(|&y| before[c.index(x, y, z)] == Material::Soil).collect();
            let mut turned = 0;
            for y in 0..c.height {
                let (b, a) = (before[c.index(x, y, z)], after[c.index(x, y, z)]);
                if a == b {
                    continue;
                }
                if b == Material::Soil && a == Material::Rock && run.contains(&y) {
                    turned += 1;
                } else if outcrops && b == Material::Air && a == Material::Rock && y == t + 1 {
                    raised.push((x, z, t));
                } else {
                    panic!("{label}: ({x}, {y}, {z}) went {b:?} -> {a:?}; the skyline was {t}, its top soil run {run:?}");
                }
            }
            assert!(turned == 0 || turned == run.len(), "{label}: ({x}, {z}) turned {turned} of its top run of {}", run.len());
            columns += usize::from(turned > 0);
        }
    }
    (columns, raised)
}

fn ways(amount: f64) -> [(&'static str, ExposedRock); 5] {
    let one = |f: fn(&mut ExposedRock, f64)| {
        let mut s = ExposedRock::default();
        f(&mut s, amount);
        s
    };
    [
        ("crests", one(|s, a| s.crests = a)),
        ("ledges", one(|s, a| s.ledges = a)),
        ("scree", one(|s, a| s.scree = a)),
        ("outcrops", one(|s, a| s.outcrops = a)),
        ("all four", ExposedRock { crests: amount, ledges: amount, scree: amount, outcrops: amount }),
    ]
}

/// **Requirements 1 and 2**, bounded property: on 3 seeds of varied ground on a ring and a
/// torus, each way alone and all four together, at amounts from 0 to 1, the bare faces
/// never fall as the amount rises, at 1 more are bare than were, and every pass changes only
/// top soil runs (wholly) and raised cores.
///
/// Catches: a threshold that moves the wrong way with the amount (fewer bare at more); the
/// conversion reaching past rock into a soil pocket, or through air into a hall floor; part
/// of a run turned; any height change but a one-voxel outcrop core.
#[test]
fn more_asked_never_bares_less_and_only_top_soil_runs_turn() {
    const AMOUNTS: [f64; 9] = [0.0, 0.05, 0.2, 0.35, 0.5, 0.65, 0.8, 0.95, 1.0];
    for topology in [Topology::Ring, Topology::Torus] {
        for seed in 1..=3u64 {
            let c = config(topology, 48, 32, 40);
            let before = rough(&c, seed);
            let today = bare(&c, &before);
            for k in 0..5 {
                let mut last = today;
                for a in AMOUNTS {
                    let (name, s) = ways(a)[k];
                    let label = format!("{topology:?} seed {seed} {name} {a}");
                    let mut m = before.clone();
                    expose_in(&c, &s, &mut m, None, &[]);
                    if a == 0.0 {
                        assert!(m == before, "{label}: nothing asked changed the ground");
                    }
                    only_top_runs(&c, &before, &m, s.outcrops > 0.0, &label);
                    let n = bare(&c, &m);
                    assert!(n >= last, "{label}: {n} bare faces, fewer than {last} at the amount before");
                    last = n;
                }
                assert!(last > today, "{topology:?} seed {seed} {}: nothing bared at 1", ways(1.0)[k].0);
            }
        }
    }
}

/// **Requirement 3, lake beds and the shore.** Varied ground with the water's datum at row
/// 9 (water stands in rows 0..=8): no column whose skyline is at or under the water (a bed),
/// or one voxel (0.125 m) above it, changes with every way at 1; higher ground does.
///
/// Catches: the shore test dropped or measured from the wrong row (a bed or the shore
/// bared).
#[test]
fn lake_beds_and_the_shore_keep_their_soil() {
    let datum = 9u32;
    for seed in 1..=3u64 {
        let c = config(Topology::Torus, 48, 32, 40);
        let before = rough(&c, seed);
        let mut m = before.clone();
        expose_in(&c, &ways(1.0)[4].1, &mut m, Some(datum), &[]);
        let mut higher = 0;
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                let t = top(&c, &before, x, z).unwrap();
                let same = (0..c.height).all(|y| before[c.index(x, y, z)] == m[c.index(x, y, z)]);
                if t <= datum {
                    assert!(same, "seed {seed}: ({x}, {z}) with its skyline at {t}, under or within a voxel of the water (datum {datum}), changed");
                } else if !same {
                    higher += 1;
                }
            }
        }
        assert!(higher > 0, "seed {seed}: fixture: ground above the shore is bared");
    }
}

/// **Requirement 3, channels.** A torus plain at row 8 cut by one-voxel grooves along x
/// (every third row of z sits at 7: higher ground on both sides along z), and varied ground,
/// with outcrops at 0.5 and 1: no raised core ends lower than both its neighbours along
/// either axis, and none stands in a groove; cores are raised on the plain.
///
/// Catches: the channel test dropped or checking one axis only (cores raised in grooves).
#[test]
fn a_raised_outcrop_core_never_sits_in_a_channel() {
    let c = config(Topology::Torus, 48, 24, 48);
    let groove = |z: u32| z % 3 == 1;
    let mut grooved = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            let t = if groove(z) { 7 } else { 8 };
            grooved[c.index(x, 0, z)] = Material::Bedrock;
            for y in 1..=t {
                grooved[c.index(x, y, z)] = if y > t - 2 { Material::Soil } else { Material::Rock };
            }
        }
    }
    let grounds = [("grooved", c.clone(), grooved), ("rough 1", config(Topology::Torus, 48, 32, 40), Vec::new()), ("rough 2", config(Topology::Torus, 48, 32, 40), Vec::new())];
    let mut total = 0;
    for (k, (name, c, ground)) in grounds.into_iter().enumerate() {
        let before = if ground.is_empty() { rough(&c, k as u64) } else { ground };
        for amount in [0.5, 1.0] {
            let s = ExposedRock { outcrops: amount, ..ExposedRock::default() };
            let mut m = before.clone();
            expose_in(&c, &s, &mut m, None, &[]);
            let label = format!("{name} outcrops {amount}");
            let (_, raised) = only_top_runs(&c, &before, &m, true, &label);
            let after_top = |x: i64, z: i64| top(&c, &m, x.rem_euclid(i64::from(c.width)), z.rem_euclid(i64::from(c.depth)) as u32).unwrap();
            for &(x, z, _) in &raised {
                let zi = i64::from(z);
                let t = after_top(x, zi);
                let along_x = after_top(x - 1, zi) > t && after_top(x + 1, zi) > t;
                let along_z = after_top(x, zi - 1) > t && after_top(x, zi + 1) > t;
                assert!(!along_x && !along_z, "{label}: a core raised to {t} at ({x}, {z}) sits in a channel");
                if name == "grooved" {
                    assert!(!groove(z), "{label}: a core raised in a groove at ({x}, {z})");
                }
            }
            total += raised.len();
            if name == "grooved" {
                assert!(!raised.is_empty(), "fixture: {label} raises cores on the plain");
            }
        }
    }
    assert!(total > 0);
}

/// **Requirement 3, raised lakes.** A torus plateau (skyline 20, three voxels of soil) with
/// an 8 x 8 bowl sunk to a floor at 6 (1.75 m, a cliff at every amount), declared a raised
/// lake: with every way at 1 no column of the bowl, nor within 0.25 m (two voxels) of it,
/// changes. The same ground without the declaration has some of them bared, so the
/// declaration is what keeps them.
///
/// Catches: the raised lakes' keep mask not built or not read by `expose`.
#[test]
fn a_raised_lake_s_bowl_and_rim_keep_their_soil() {
    let near = |x: u32, z: u32| (12..24).contains(&x) && (12..24).contains(&z);
    let mut changed_near = Vec::new();
    for declared in [true, false] {
        let mut c = config(Topology::Torus, 40, 28, 40);
        c.exposed_rock = ways(1.0)[4].1;
        if declared {
            c.raised_lakes = vec![RaisedLake { at: [18, 10, 18], level_y: 18, ..RaisedLake::default() }];
        }
        let mut ground = vec![Material::Air; c.cells()];
        for z in 0..c.depth {
            for x in 0..c.width {
                let bowl = (14..22).contains(&x) && (14..22).contains(&z);
                let t = if bowl { 6 } else { 20 };
                ground[c.index(x.into(), 0, z)] = Material::Bedrock;
                for y in 1..=t {
                    ground[c.index(x.into(), y, z)] = if y > t - 3 { Material::Soil } else { Material::Rock };
                }
            }
        }
        let mut world = World::from_terrain(c.clone(), ground).expect("fixture: the bowl world");
        let before = world.view().material.to_vec();
        expose(&mut world);
        let after = world.view().material.to_vec();
        only_top_runs(&c, &before, &after, true, &format!("raised lake declared {declared}"));
        let mut near_changed = 0;
        let mut far_changed = 0;
        for z in 0..c.depth {
            for x in 0..c.width {
                let same = (0..c.height).all(|y| before[c.index(x.into(), y, z)] == after[c.index(x.into(), y, z)]);
                if !same && near(x, z) {
                    near_changed += 1;
                } else if !same {
                    far_changed += 1;
                }
            }
        }
        assert!(far_changed > 0, "fixture: declared {declared}: the plateau away from the bowl is bared");
        changed_near.push(near_changed);
    }
    assert_eq!(changed_near[0], 0, "columns of a raised lake's bowl or rim were bared");
    assert!(changed_near[1] > 0, "fixture: without the declaration the bowl's lip and foot are bared");
}

fn terrarium_small() -> Config {
    let t = Terrarium::preset("terrarium-small").unwrap();
    Config { width: 160, height: 72, depth: 24, voxel_m: VM, seed: 5, landform: Landform::Terrarium(t), ..Config::default() }
}

fn staged() -> Config {
    Config { width: 96, height: 48, depth: 32, voxel_m: 0.25, seed: 3, landform: Landform::Staged(cubarium_voxel::Recipe::DEFAULT), ..Config::default() }
}

fn planned() -> Config {
    let mut s = cubarium_voxel::terrain_plan::Settings::default();
    s.random_translation = false;
    Config { width: 128, height: 64, depth: 128, voxel_m: 0.25, seed: 3, topology: Topology::Torus, landform: Landform::Planned(s), ..Config::default() }
}

fn generated(c: &Config) -> Vec<Material> {
    let mut w = World::empty(c.clone());
    cubarium_voxel::generate::landform(&mut w);
    w.view().material.to_vec()
}

/// **Requirement 4.** The terrarium, the staged generator and the planned generator, each
/// generated with no exposed rock and with every way at 1: the second differs from the
/// first only by top soil runs turned (wholly) and raised cores, it bares something, and no
/// column it changed holds standing water (deeper than 5 cm, a pool not a film) in the
/// world as founded without it: lake and pool beds keep what they were built with.
///
/// Catches: the pass not run (or run before the generator's last word) for a generator; a
/// pass that bares a bed water stands on.
#[test]
fn every_generator_takes_the_pass_and_no_bed_water_stands_on_is_bared() {
    let mut beds = Vec::new();
    for (name, off) in [("terrarium", terrarium_small()), ("staged", staged()), ("planned", planned())] {
        let on = Config { exposed_rock: ways(1.0)[4].1, ..off.clone() };
        let (before, after) = (generated(&off), generated(&on));
        let (columns, _) = only_top_runs(&off, &before, &after, true, name);
        assert!(columns > 0, "{name}: nothing bared with every way at 1");
        let founded = World::new(off.clone());
        assert!(founded.view().material == before.as_slice(), "fixture: {name} founds the ground it generates");
        let view = founded.view();
        let mut wet = Vec::new();
        for z in 0..off.depth {
            for x in 0..i64::from(off.width) {
                let same = (0..off.height).all(|y| before[off.index(x, y, z)] == after[off.index(x, y, z)]);
                if same {
                    continue;
                }
                let t = top(&off, &before, x, z).unwrap();
                let depth = view.water_depth_m(x, t, z);
                if depth > 0.05 {
                    wet.push((x, t, z, depth));
                }
            }
        }
        if !wet.is_empty() {
            beds.push(format!("{name}: {} of {columns} bared columns hold standing water, e.g. {:?}", wet.len(), &wet[..wet.len().min(4)]));
        }
    }
    assert!(beds.is_empty(), "beds bared: {beds:#?}");
}

/// **Requirement 5.** The small terrarium founded with ledges 0.5 and outcrops 1 saves and
/// loads with the same `exposed_rock` and the same ground.
///
/// Catches: the table skipped by the save, or read back as none.
#[test]
fn a_world_founded_with_exposed_rock_reloads_with_the_same_settings() {
    let s = ExposedRock { ledges: 0.5, outcrops: 1.0, ..ExposedRock::default() };
    let world = World::new(Config { exposed_rock: s, ..terrarium_small() });
    let back = World::load(&world.save()).expect("the save loads");
    assert_eq!(back.config().exposed_rock, s);
    assert!(back.view().material == world.view().material, "the reloaded ground differs");
}

/// **Requirement 6.** `--set world.exposed_rock.ledges=0.5`, parsed as the command line
/// parses it, on a `[world]` table that does not name `exposed_rock`: the leaf is set and
/// nothing else in the config moves. Set back to 0 the config writes no key. A raised lake's
/// leaf on a config with no raised lakes, and an unknown leaf under `exposed_rock`, are
/// refused and leave the config as it was.
///
/// Catches: parents made for every optional row (a wildcard row accepting a missing
/// parent), a stray table written on refusal, zeros written as a key.
#[test]
fn set_reaches_a_table_the_config_left_out_and_a_wildcard_row_still_refuses() {
    let mut table: toml::Table = "[landform]\npreset = \"terrarium-small\"\n".parse().unwrap();
    table.insert("voxel_m".into(), toml::Value::Float(VM));
    let original = cubarium_voxel::world_config_from_table(table).unwrap();
    assert!(original.exposed_rock.is_none(), "fixture: the file names no exposed rock");
    let reg = cubarium_voxel::registry::world();

    let mut c = original.clone();
    reg.apply(&mut c, &[cubarium_voxel::registry::parse_set("world.exposed_rock.ledges=0.5").unwrap()]).expect("--set on a missing table");
    assert_eq!(c.exposed_rock, ExposedRock { ledges: 0.5, ..ExposedRock::default() });
    let mut rest = c.clone();
    rest.exposed_rock = ExposedRock::default();
    assert_eq!(toml::to_string(&rest).unwrap(), toml::to_string(&original).unwrap(), "--set moved something besides the leaf");

    reg.apply(&mut c, &[cubarium_voxel::registry::parse_set("world.exposed_rock.ledges=0").unwrap()]).unwrap();
    let text = toml::to_string(&c).unwrap();
    assert!(!text.contains("exposed_rock"), "all zeros wrote a key: {text}");

    for refused in ["world.raised_lakes.0.level_y=5", "world.exposed_rock.nope=1"] {
        let mut c = original.clone();
        let e = reg.apply(&mut c, &[cubarium_voxel::registry::parse_set(refused).unwrap()]);
        assert!(e.is_err(), "`{refused}` was accepted");
        assert_eq!(toml::to_string(&c).unwrap(), toml::to_string(&original).unwrap(), "`{refused}` changed the config");
    }
}
