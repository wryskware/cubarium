//! **ROOT-WATER-TESTS**: independent tests of root water that is really shared (Wrysk
//! 2026-12-14, `design/flora.md` "How close plants stand"), written apart from the
//! implementers' `root_water_tests.rs`. Every expectation is worked by hand from the rule on a
//! small fixture:
//!
//! - income follows the drink: `μ = μ_soil · got / asked`, exactly the soil's when every
//!   voxel gave the stand its full ask;
//! - roots grow: an upright stand's box is `(round(depth · f), max(round(radius · f),
//!   round(crown voxels)))`, `f` its crown radius over its grown crown radius, ground cover
//!   and fungi keeping the species' box;
//! - the bigger drinks first: in a voxel two or more stands share, stands take their full
//!   asks in order of wood (ties to the lower id) out of the stands' proportional share; the
//!   vines and the ground-cover field keep theirs.
//!
//! The two-stand fixture: soil one row deep under the support (`FACE_Y`), every root box
//! 3 x 3 columns and one row (`radius 1, depth 1`), the bigger stand at x = 5, the smaller at
//! x = 6, both at z = 6. They share columns x = 5, 6 (6 voxels); x = 4 is the bigger's own
//! (3 voxels), x = 7 the smaller's (3 voxels). On uniform soil a stand's ask is spread evenly
//! over its 9 voxels (`share_over_box` by drinkable water), `a` per voxel for the bigger and
//! `b` for the smaller.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};

use super::{Drink, Target, drink, drinkable_m3, root_dims};
use crate::{Command, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed};

const VOXEL_M: f64 = 0.125;
const FACE_Y: u32 = 4;
const LB: Species = Species::Lanternberry;

fn fc_pore() -> f64 {
    cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil)
}

fn wp_pore() -> f64 {
    cubarium_voxel::Materials::DEFAULT.wilting_point(Material::Soil)
}

/// `width x depth` soil columns, rows 1 to `FACE_Y`, each voxel's pore fraction from
/// `pore(x, y, z)`; open sky, no rain.
fn soil(width: u32, depth: u32, pore: impl Fn(i64, u32, u32) -> f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 40,
        depth,
        voxel_m: VOXEL_M,
        seed: 9,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..i64::from(width) {
        for z in 0..depth {
            for y in 1..=FACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore(x, y, z) * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn wet(width: u32, depth: u32) -> World {
    soil(width, depth, |_, _, _| fc_pore())
}

/// Nothing reproduces or cures; otherwise the decided defaults at the test's cell size.
fn quiet(voxel_m: f64) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(voxel_m);
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c
}

fn plant(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species, wood: f64) {
    assert!(flora.apply(world, Command::Seed { x: x.into(), z, species, wood }), "fixture: seed at ({x}, {z})");
}

/// `|got - want| <= rel · |want|`.
fn near(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got:e}, want {want:e}");
}

/// The two-stand fixture's config: species boxes (`roots_grow` off, so the box is the
/// subject's, not the crown's), lanternberry radius 1, depth 1.
fn pair_config() -> FloraConfig {
    let mut c = quiet(VOXEL_M);
    c.roots_grow = false;
    (c.species_mut(LB).rooting_radius, c.species_mut(LB).rooting_depth) = (1, 1);
    c
}

/// The bigger lanternberry (grown) at x = 5, the smaller (80 % of the wood) at x = 6.
fn pair(c: FloraConfig, world: &World) -> Flora {
    let wood = c.species(LB).wood_max;
    let mut flora = Flora::new(c);
    plant(&mut flora, world, 5, 6, LB, wood);
    plant(&mut flora, world, 6, 6, LB, 0.8 * wood);
    assert!(flora.stands[0].site.x == 5 && flora.stands[1].site.x == 6, "fixture: stand order");
    flora
}

fn is_shared(x: i64, y: u32, z: u32) -> bool {
    y == FACE_Y && (5..=6).contains(&x) && (5..=7).contains(&z)
}

/// **The bigger stand, fed in full, earns as before; the smaller earns by what it got**
/// (the chained tick). At the probe step `DT` nothing is short: each takes its ask, `9a0`
/// and `9b0`. The ask is proportional to the step, so a step `s` times longer asks `a = s a0`
/// per voxel; `s` is chosen so `a = 0.8 D` (`D` a voxel's water above wilting), and the
/// smaller's `b = r a` with `r = b0 / a0 > 0.25`, so `a + b > D` in the shared voxels.
///
/// By hand: the bigger takes `a` from all 9 voxels: `9a`, and its `μ` is the soil's (got =
/// asked). The smaller takes `b` from its 3 own voxels and the rest `D - a` from the 6 shared:
/// `got = 3b + 6(D - a)`, `μ = μ_soil · got / 9b`.
#[test]
fn the_bigger_stand_fed_in_full_earns_as_before_and_the_smaller_by_what_it_got() {
    let world = wet(12, 12);
    let d = drinkable_m3(&world.view(), world.config().index(5, FACE_Y, 6));
    assert!(d > 0.0, "fixture: water above wilting");
    let run = |follows: bool, dt: f64| -> Vec<Drink> {
        let mut c = pair_config();
        c.income_follows_drink = follows;
        let mut flora = pair(c, &world);
        let mut w = world.clone();
        drink(&mut flora, &mut Target::Now(&mut w), 1, dt)
    };
    let probe = run(true, DT);
    let (a0, b0) = (probe[0].taken_m3 / 9.0, probe[1].taken_m3 / 9.0);
    let r = b0 / a0;
    assert!(a0 > 0.0 && r > 0.3 && r < 1.0, "fixture: the smaller asks less, but not much less (r = {r})");
    assert!(a0 + b0 < 0.01 * d, "fixture: nothing is short at the probe step");
    let dt = DT * 0.8 * d / a0;
    let (a, b) = (0.8 * d, r * 0.8 * d);
    assert!(a + b > d, "fixture: the shared voxels are short");

    let got = run(true, dt);
    let soil = run(false, dt);
    near(got[0].taken_m3, 9.0 * a, 1e-9, "the bigger takes its full ask everywhere");
    near(got[0].moisture, soil[0].moisture, 1e-12, "the bigger, fed in full, earns the soil's μ");
    let small_got = 3.0 * b + 6.0 * (d - a);
    near(got[1].taken_m3, small_got, 1e-9, "the smaller: its own voxels' ask and the shared voxels' rest");
    near(got[1].moisture, soil[1].moisture * small_got / (9.0 * b), 1e-9, "the smaller's μ is the soil's times got / asked");
    assert!(got[1].moisture < 0.9 * soil[1].moisture, "fixture: the smaller's income is cut");
}

/// **The overlapped tick's shortfall comes off the smaller stand first.** The plan is read off
/// a wet copy at `DT`, where nothing is short: the bigger is credited `9a`, the smaller `9b`
/// (the step's growth records the credit as `water_m3`, `step.rs` `stand.water_m3 =
/// drink.taken_m3`). By the settle the live world's shared voxels hold only `X = a + b/2`
/// above wilting. By hand, per shared voxel: the bigger still takes its `a` (X > a), the
/// smaller gets `X - a = b/2`, so it is debited `b/2` there: the bigger keeps `9a`, the
/// smaller ends at `9b - 6 · b/2 = 6b`, and the soil lost what they hold. Off, each shared
/// voxel's `X` is split by the asks and the bigger is debited too:
/// `3a + 6 · X · a / (a + b)`.
#[test]
fn an_overlapped_shortfall_comes_off_the_smaller_stand_first() {
    let plan_world = wet(12, 12);
    let cap = plan_world.config().materials.pore_capacity(Material::Soil) * plan_world.config().voxel_volume();
    for bigger_first in [true, false] {
        let mut c = pair_config();
        c.bigger_drinks_first = bigger_first;
        let mut flora = pair(c, &plan_world);
        let plan = drink(&mut flora, &mut Target::Planned(&plan_world), 1, DT);
        let (a, b) = (plan[0].taken_m3 / 9.0, plan[1].taken_m3 / 9.0);
        let d = drinkable_m3(&plan_world.view(), plan_world.config().index(5, FACE_Y, 6));
        assert!(a > b && b > 0.0 && a + b < 0.01 * d, "fixture: the plan is not short ({a:e}, {b:e} of {d:e})");
        for (k, s) in flora.stands.iter_mut().enumerate() {
            s.water_m3 = plan[k].taken_m3;
        }
        let x = a + 0.5 * b;
        let mut live = soil(12, 12, |xx, y, z| if is_shared(xx, y, z) { wp_pore() + x / cap } else { fc_pore() });
        let shared_voxel = live.config().index(5, FACE_Y, 6);
        near(drinkable_m3(&live.view(), shared_voxel), x, 1e-9, "fixture: the live shared voxel");
        let before = live.pore_m3();
        flora.settle_drink(&mut live);
        let (big, small) = (flora.stands[0].water_m3, flora.stands[1].water_m3);
        if bigger_first {
            near(big, 9.0 * a, 1e-9, "the bigger keeps all it was credited");
            near(small, 6.0 * b, 1e-6, "the smaller loses the shortfall");
        } else {
            near(big, 3.0 * a + 6.0 * x * a / (a + b), 1e-6, "off: the bigger shares the shortfall by its ask");
        }
        near(before - live.pore_m3(), big + small, 1e-6, "the soil lost what the stands hold");
    }
}

/// **Equal wood: the lower id drinks first**, not the first in stand order. Two lanternberries
/// with the same wood, radius 1 and depth 3, the one at x = 6 seeded first (the lower id) but
/// second in stand order. A long step asks more than any voxel holds. By hand: the lower id
/// takes every voxel it reaches (columns 5 to 7); the other gets only its own column, x = 4.
/// Off, equal asks split the shared voxels equally.
#[test]
fn with_equal_wood_the_lower_id_drinks_first() {
    let world = wet(12, 12);
    let run = |bigger_first: bool| -> Vec<Drink> {
        let mut c = quiet(VOXEL_M);
        c.roots_grow = false;
        c.bigger_drinks_first = bigger_first;
        (c.species_mut(LB).rooting_radius, c.species_mut(LB).rooting_depth) = (1, 3);
        let wood = 0.7 * c.species(LB).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 6, 6, LB, wood);
        plant(&mut flora, &world, 5, 6, LB, wood);
        let (left, right) = (&flora.stands[0], &flora.stands[1]);
        assert!(left.site.x == 5 && right.site.x == 6 && right.id < left.id, "fixture: x = 6 has the lower id, second in order");
        let mut w = world.clone();
        drink(&mut flora, &mut Target::Now(&mut w), 1, 1e7)
    };
    let view = world.view();
    let sum = |xs: std::ops::RangeInclusive<i64>| -> f64 {
        let mut s = 0.0;
        for x in xs {
            for z in 5..=7 {
                for y in 2..=FACE_Y {
                    s += drinkable_m3(&view, world.config().index(x, y, z));
                }
            }
        }
        s
    };
    let got = run(true);
    near(got[1].taken_m3, sum(5..=7), 1e-9, "the lower id (x = 6) takes all it reaches");
    near(got[0].taken_m3, sum(4..=4), 1e-9, "the higher id (x = 5) only its own column");
    let off = run(false);
    near(off[0].taken_m3, off[1].taken_m3, 1e-9, "off: equal asks, equal shares");
}

/// **Vines and the ground-cover field keep their proportional share of a voxel stands
/// share.** One drinkable voxel (x = 1, 1 m cells, one soil row, everything else at wilting)
/// reached by a grown lanternberry (x = 0), a half-grown one (x = 5, the ring wraps), the
/// field's springturf (x = 3) and a latticevine rooted at x = 1 on the rock wall at x = 2. The
/// voxel is overbooked. By hand, against the switch off (all shares proportional): the vine's
/// and the field's receipts are the same, the stands' total is the same, and the bigger takes
/// the stands' whole share (its ask is above it), the smaller nothing.
#[test]
fn vines_and_the_field_keep_their_proportional_share_of_a_shared_voxel() {
    let stock = 1.0 / 8192.0;
    let make_world = || -> World {
        let mut w = World::empty(VoxelConfig {
            width: 6,
            height: 8,
            depth: 1,
            voxel_m: 1.0,
            seed: 5,
            rain_m_per_s: 0.0,
            topology: Topology::Ring,
            // Every side face is a wall the vine may hold (the turf-water vine fixture's).
            soil_hold_deg: 0.0,
            ..VoxelConfig::default()
        });
        let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
        for x in 0..6 {
            w.apply(WorldCommand::AddWater { x, y: 1, z: 0, volume_m3: wp_pore() * cap + if x == 1 { stock } else { 0.0 } });
            w.apply(WorldCommand::SetMaterial { x, y: 1, z: 0, material: Material::Soil });
        }
        for y in 2..=4 {
            w.apply(WorldCommand::SetMaterial { x: 2, y, z: 0, material: Material::Rock });
        }
        w
    };
    let at = |x: u32| Site { x, y: 1, z: 0 };
    let run = |bigger_first: bool| -> [f64; 4] {
        let mut world = make_world();
        let mut c = quiet(1.0);
        c.roots_grow = false;
        c.bigger_drinks_first = bigger_first;
        c.groundcover_field = true;
        for (sp, radius, rate) in [(LB, 2, 1.0), (Species::Springturf, 2, 0.05)] {
            let s = c.species_mut(sp);
            (s.rooting_radius, s.rooting_depth) = (radius, 1);
            s.transpiration_m_per_s = rate;
            (s.wilt_water, s.full_water) = (0.0, 1e-6);
        }
        let v = &mut c.latticevine;
        (v.rooting_depth, v.rooting_radius) = (1, 0);
        v.transpiration_m3_per_s = 0.05;
        (v.wilt_water, v.full_water) = (0.0, 1e-6);
        v.seep_drinker = false;
        (v.spread_cost, v.sister_cost, v.spur_reserve_min) = (1e12, 1e12, 1e12);
        let wood = c.species(LB).wood_max;
        let turf_wood = c.species(Species::Springturf).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 0, 0, LB, wood);
        plant(&mut flora, &world, 5, 0, LB, 0.5 * wood);
        plant(&mut flora, &world, 3, 0, Species::Springturf, turf_wood);
        let vine = flora
            .seed_vine(&world, VineSeed { root: at(1), first: Face::new(2, 2, 0, FaceDir::NegX), reserve: 1.0, lineage: None })
            .expect("fixture: a wall face at the vine's foot");
        assert_eq!(flora.stands.len(), 2, "fixture: the turf is in the field, not a stand");
        let before = world.pore_m3();
        flora.step(&mut world);
        near(before - world.pore_m3(), stock, 1e-9, "fixture: the voxel is emptied (overbooked)");
        let v = flora.view();
        [
            v.stand_at(at(0)).unwrap().water_m3,
            v.stand_at(at(5)).unwrap().water_m3,
            v.field.cell_at(at(3)).unwrap().stock(Species::Springturf).unwrap().water_m3,
            v.cover.vine(vine).unwrap().drank_m3,
        ]
    };
    let off = run(false);
    let on = run(true);
    assert!(off.iter().all(|&g| g > 0.0), "fixture: all four drink from the voxel off: {off:?}");
    near(on[2], off[2], 1e-9, "the field's share does not depend on the order");
    near(on[3], off[3], 1e-9, "the vine's share does not depend on the order");
    near(on[0] + on[1], off[0] + off[1], 1e-9, "the stands' share does not depend on the order");
    near(on[0], off[0] + off[1], 1e-9, "the bigger takes the stands' whole share");
    assert_eq!(on[1], 0.0, "the smaller gets nothing");
}

/// **A cached root box follows the plant across a .5-voxel boundary.** A lanternberry made
/// linear (no seedling cap, crown radius 0 to 0.5 m over wood 0 to 1, box radius 1 and depth
/// 4). At wood 0.37: `f = 0.37`, depth `round(1.48) = 1`, radius `max(round(0.37),
/// round(1.48)) = 1`. At 0.375 the crown is exactly 1.5 voxels and the depth `4 · 0.375 =
/// 1.5`: both round up, `(2, 2)`. The drink at 0.37 builds the cached box; the same layer
/// drinking again at 0.375, on the same world, must reach the new column 2 east and the new
/// row under the support. A long step drains every voxel reached to wilting.
#[test]
fn a_cached_root_box_follows_the_plant_across_a_half_voxel_boundary() {
    let mut c = quiet(VOXEL_M);
    {
        let s = c.species_mut(LB);
        s.wood_max = 1.0;
        s.alive_min = 0.01;
        s.crown_radius_m = [0.0, 0.5];
        s.profile[0].height_m_max = None;
        (s.rooting_depth, s.rooting_radius) = (4, 1);
    }
    assert!(c.roots_grow, "fixture: the decided default");
    let sc = c.species(LB);
    assert_eq!(sc.crown_radius(0.375, VOXEL_M), 1.5, "fixture: the crown on the boundary");
    let mut world = wet(12, 12);
    let mut flora = Flora::new(c.clone());
    plant(&mut flora, &world, 6, 6, LB, 0.37);
    assert_eq!(root_dims(&c, &flora.stands[0]), (1, 1));
    let pore = |w: &World, dx: i64, y: u32| w.view().pore(w.config().index(6 + dx, y, 6));
    let (full, wp) = (pore(&world, 0, FACE_Y), wp_pore());
    drink(&mut flora, &mut Target::Now(&mut world), 1, 1e7);
    near(pore(&world, 1, FACE_Y), wp, 1e-9, "wood 0.37: one column east drained");
    assert_eq!(pore(&world, 2, FACE_Y), full, "wood 0.37: two columns east untouched");
    assert_eq!(pore(&world, 0, FACE_Y - 1), full, "wood 0.37: the row under the support untouched");

    flora.stands.iter_mut().for_each(|s| s.wood = 0.375);
    assert_eq!(root_dims(&c, &flora.stands[0]), (2, 2), "both .5s round up");
    drink(&mut flora, &mut Target::Now(&mut world), 1, 1e7);
    near(pore(&world, 2, FACE_Y), wp, 1e-9, "wood 0.375: two columns east drained");
    near(pore(&world, 0, FACE_Y - 1), wp, 1e-9, "wood 0.375: the row under the support drained");
    assert_eq!(pore(&world, 3, FACE_Y), full, "wood 0.375: three columns east untouched");
    assert_eq!(pore(&world, 0, FACE_Y - 2), full, "wood 0.375: two rows down untouched");
}

/// **Ground cover and fungi keep the species' box; a grown crown narrower than the box keeps
/// the box.** A springturf stand (field off) and a glowcap, each small (`f` under 1, so a
/// scaled box would be shallower), read their species' box. A siphonreed grown (`f = 1`) whose
/// crown rounds to no more than its box radius reads its species' box.
#[test]
fn ground_cover_fungi_and_narrow_crowns_keep_the_species_box() {
    let mut c = quiet(VOXEL_M);
    // The glowcap's crown made to grow with its wood, so a scaled box would differ.
    c.species_mut(Species::Glowcap).crown_radius_m = [0.05, 0.75];
    assert!(c.roots_grow && !c.groundcover_field, "fixture: roots grow, the turf is a stand");
    let world = wet(16, 16);
    let mut flora = Flora::new(c.clone());
    let small = |sp: Species| {
        let sc = c.species(sp);
        (sc.alive_min * 1.5).max(0.05 * sc.wood_max).min(sc.wood_max)
    };
    plant(&mut flora, &world, 3, 3, Species::Springturf, small(Species::Springturf));
    plant(&mut flora, &world, 10, 3, Species::Glowcap, small(Species::Glowcap));
    let reed = c.species(Species::Siphonreed);
    plant(&mut flora, &world, 6, 10, Species::Siphonreed, reed.wood_max);
    assert!(
        (reed.crown_radius(reed.wood_max, VOXEL_M) + 0.5).floor() <= f64::from(reed.rooting_radius),
        "fixture: the grown siphonreed's crown is no wider than its box"
    );
    for s in flora.stands.iter() {
        let sc = c.species(s.species);
        let full = (sc.rooting_depth, sc.rooting_radius);
        if s.species != Species::Siphonreed {
            let f = sc.crown_radius_m_at(s.wood) / sc.crown_radius_m_at(sc.wood_max);
            // The upright plants' rule would give it another box.
            let nearest = |n: u32| (f64::from(n) * f + 0.5).floor() as u32;
            let crown = (sc.crown_radius(s.wood, VOXEL_M) + 0.5).floor() as u32;
            let upright = (nearest(sc.rooting_depth).max(1), nearest(sc.rooting_radius).max(crown));
            assert_ne!(upright, full, "fixture: {:?} would get another box as an upright plant (f {f})", s.species);
        }
        assert_eq!(root_dims(&c, s), full, "{:?} keeps its species' box", s.species);
    }
    assert_eq!(flora.stands.len(), 3, "fixture: all three are stands");
}

/// **Water is conserved over overlapped steps with shortfalls, at 1 and 4 threads alike.** A
/// field planted on every column with woods that differ (wide, overlapping boxes, roots
/// grown; the world wider than the widest box), transpiration raised so each plan takes a
/// good part of the soil. Each step plans off a read copy; before the settle, the live world
/// loses 90 % of the water of every other soil voxel, so the settle is short in many voxels. At every settle: what the soil lost is what the stands now hold
/// (credits less debits), and the layer's `transpired_m3` and the world's
/// `transpiration_out` both moved by that; at least two of the three settles were short. Both thread counts give the same bytes.
#[test]
fn water_is_conserved_over_overlapped_steps_with_shortfalls_at_one_and_four_threads() {
    const WIDTH: u32 = 40;
    let world0 = wet(WIDTH, 16);
    let mut c = quiet(VOXEL_M);
    let species = [Species::Lanternberry, Species::Bloomcrown, Species::Umbrellafrond, Species::Vaulttree];
    for sp in species {
        c.species_mut(sp).transpiration_m_per_s *= 1e5;
        let sc = c.species(sp);
        let reach = sc.rooting_radius.max((sc.crown_radius(sc.wood_max, VOXEL_M) + 0.5).floor() as u32);
        assert!(2 * reach + 1 < WIDTH, "fixture: {sp:?}'s widest box fits in the ring");
    }
    let mut flora0 = Flora::new(c.clone());
    let mut k = 7u64;
    for z in 0..16 {
        for x in 0..WIDTH {
            k = k.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let sp = species[(k >> 33) as usize % species.len()];
            let sc = c.species(sp);
            let t = ((k >> 11) % 1000) as f64 / 1000.0;
            plant(&mut flora0, &world0, x, z, sp, sc.alive_min + t * (sc.wood_max - sc.alive_min));
        }
    }
    let n = flora0.stands.len();
    assert!(n > 300, "fixture: {n} stands");
    let run = |threads: usize| -> Vec<(Vec<u64>, Vec<u64>)> {
        let (mut flora, mut live) = (flora0.clone(), world0.clone());
        let mut out = Vec::new();
        let mut short_steps = 0;
        for step in 0..3 {
            let copy = live.clone();
            flora.step_planned(&copy, threads);
            assert!(flora.drink_pending(), "step {step}: a plan");
            assert_eq!(flora.stands.len(), n, "fixture: step {step} kept every stand");
            let credited: f64 = flora.stands.iter().map(|s| s.water_m3).sum();
            // Something else takes 90 % of the water of every other soil voxel meanwhile.
            let mut batch = Vec::new();
            {
                let view = live.view();
                for x in 0..i64::from(WIDTH) {
                    for z in 0..16u32 {
                        for y in 1..=FACE_Y {
                            if (x + i64::from(z) + i64::from(y)) % 2 == 0 {
                                let i = live.config().index(x, y, z);
                                batch.push((i, 0.9 * drinkable_m3(&view, i)));
                            }
                        }
                    }
                }
            }
            let mut gave = Vec::new();
            live.withdraw_pores(&batch, &mut gave);
            let (soil0, tr0, out0) = (live.pore_m3(), flora.ledger.transpired_m3, live.view().ledger.transpiration_out);
            flora.settle_drink(&mut live);
            let lost = soil0 - live.pore_m3();
            let held: f64 = flora.stands.iter().map(|s| s.water_m3).sum();
            short_steps += usize::from(held < 0.999 * credited);
            near(held, lost, 1e-9, &format!("step {step}: what the soil lost is what the stands hold"));
            near(flora.ledger.transpired_m3 - tr0, lost, 1e-9, &format!("step {step}: the layer's book"));
            near(live.view().ledger.transpiration_out - out0, lost, 1e-9, &format!("step {step}: the world's book"));
            let soil: Vec<u64> = (0..live.config().cells()).map(|i| live.view().pore(i).to_bits()).collect();
            let water: Vec<u64> = flora.stands.iter().map(|s| s.water_m3.to_bits()).collect();
            out.push((soil, water));
        }
        assert!(short_steps >= 2, "fixture: {short_steps} of the steps settled short");
        out
    };
    assert!(run(1) == run(4), "1 and 4 threads give the same soil and stand water bytes");
}

/// **A save from before the switches loads with all three on**, its stands kept; a save made
/// with a switch off keeps it off. The old save is the envelope the layer writes with the
/// three keys taken out of its config document.
#[test]
fn a_save_from_before_the_switches_loads_with_all_three_on() {
    #[derive(serde::Serialize)]
    struct Envelope<'a> {
        schema: u32,
        #[serde(with = "cubarium_voxel::statecodec::bytes")]
        config: Vec<u8>,
        flora: &'a Flora,
    }
    let world = wet(8, 8);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config.species(LB).wood_max;
    plant(&mut flora, &world, 3, 3, LB, wood);
    let mut doc = ciborium::Value::serialized(&flora.config).unwrap();
    let ciborium::Value::Map(m) = &mut doc else { panic!("a config is a map") };
    let keys = ["income_follows_drink", "roots_grow", "bigger_drinks_first"];
    let len = m.len();
    m.retain(|(k, _)| !k.as_text().is_some_and(|t| keys.contains(&t)));
    assert_eq!(m.len(), len - 3, "fixture: the three keys were in the document");
    let mut bytes = Vec::new();
    ciborium::into_writer(&doc, &mut bytes).unwrap();
    let save = cubarium_voxel::statecodec::encode(&Envelope { schema: crate::snapshot::SCHEMA, config: bytes, flora: &flora });
    let back = crate::snapshot::decode(&save).expect("an old save loads");
    let bc = back.config();
    assert!(bc.income_follows_drink && bc.roots_grow && bc.bigger_drinks_first, "all three on");
    assert_eq!(back.view().stands.len(), 1, "the stand came back");

    let mut off = FloraConfig::default();
    off.roots_grow = false;
    let back = crate::snapshot::decode(&crate::snapshot::encode(&Flora::new(off))).expect("loads");
    let bc = back.config();
    assert!(!bc.roots_grow && bc.income_follows_drink && bc.bigger_drinks_first, "a switch saved off stays off");
}


/// **Water is conserved when a root box is wider than a ring world.** On a ring (x wraps, z
/// does not) 9 columns wide, two lanternberries with species boxes of radius 5 (11 columns,
/// so each box meets some columns twice) stand side by side, one grown and one at half its
/// wood. A long step overbooks every voxel. Whatever the split, what the soil lost is what
/// the two stands took, with the bigger drinking first as with the proportional split.
#[test]
fn water_is_conserved_when_a_root_box_is_wider_than_a_ring_world() {
    let world = wet(9, 12);
    assert_eq!(world.config().topology, Topology::Ring, "fixture: x wraps, z does not");
    for bigger_first in [false, true] {
        let mut c = quiet(VOXEL_M);
        c.roots_grow = false;
        c.bigger_drinks_first = bigger_first;
        (c.species_mut(LB).rooting_radius, c.species_mut(LB).rooting_depth) = (5, 1);
        let wood = c.species(LB).wood_max;
        let mut flora = Flora::new(c);
        plant(&mut flora, &world, 3, 6, LB, wood);
        plant(&mut flora, &world, 4, 6, LB, 0.5 * wood);
        let mut w = world.clone();
        let before = w.pore_m3();
        let got = drink(&mut flora, &mut Target::Now(&mut w), 1, 1e7);
        let lost = before - w.pore_m3();
        assert!(lost > 0.0, "fixture: they drank");
        near(got[0].taken_m3 + got[1].taken_m3, lost, 1e-9, &format!("bigger first {bigger_first}: the stands took what the soil lost"));
    }
}
