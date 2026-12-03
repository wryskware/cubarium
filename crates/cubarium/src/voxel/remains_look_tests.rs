//! REMAINS-DRAW: a dead body's fade and shrink with its decay, through the carcass stamp.
//!
//! Contract (the brief, not the code): at decay 0 a body is drawn exactly as before the fade
//! (its lineage's body colour at `CARCASS_DARKEN`, the same cells); its colour moves toward
//! the grey, never away, as decay rises; shrink off leaves its size alone; shrink on draws it
//! in, every cell still on the ground under it.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Fauna, Remains};
use cubarium_voxel_flora::Site;

/// 48 × 12 × 24 at 0.125 m, ground tops at y 5 left of x 24 and y 3 from x 24 on.
fn stepped() -> World {
    let c = VoxelConfig { width: 48, height: 12, depth: 24, voxel_m: 0.125, ..VoxelConfig::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            let top = if x < 24 { 5 } else { 3 };
            for y in 0..=top {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A grown body of `lineage` lying along +x across the step, its record at decay `decay`
/// (rot set so that `decay_fraction` reads it; what it holds untouched, so never collapsed).
fn body_at(fauna: &mut Fauna, lineage: Founder, decay: f64) -> Remains {
    let site = Site { x: 23, y: 5, z: 12 };
    let id = fauna.lay_remains(site, lineage, 50.0, std::f64::consts::FRAC_PI_2, 0.125).expect("a body");
    let mut r = fauna.view().remains.iter().find(|r| r.id == id).cloned().expect("its record");
    let spent = fauna.config().remains.spent_fraction;
    r.rot = -(1.0 - decay * (1.0 - spent)).ln();
    assert!((r.decay_fraction(&fauna.config().remains) - decay).abs() < 1e-9, "fixture: decay {decay}");
    assert!(!r.collapsed(&fauna.config().remains), "fixture: drawn as a body");
    r
}

/// The cells a stamp of `r` under `look` wrote, and the colour of the style they hold.
fn stamp(world: &World, fauna: &Fauna, r: &Remains, look: RemainsLook) -> (Vec<(i64, i64, u32)>, [f32; 3]) {
    let view = world.view();
    let c = view.config;
    let mut grid = Animals::empty(0, 0, 0);
    grid.rebuild(&view, None);
    grid.set_remains_look(look);
    grid.stamp_remains(&view, fauna.config(), std::iter::once(r));
    let mut cells = Vec::new();
    let mut style = None;
    for z in 0..c.depth {
        for y in 0..i64::from(c.height) {
            for x in 0..i64::from(c.width) {
                if let AnimalPart::Model(s) = grid.at(x, y, z) {
                    cells.push((x, y, z));
                    assert!(style.is_none_or(|t| t == s), "one style a body");
                    style = Some(s);
                }
            }
        }
    }
    let s = style.expect("the body drew");
    (cells, grid.styles[usize::from(s)].crown)
}

/// The lineages drawn as a body (a colony leaves none).
fn lineages() -> impl Iterator<Item = Founder> {
    Founder::ALL.into_iter().filter(|&f| f != Founder::Colony)
}

fn encoded(l: [f32; 3]) -> [f32; 3] {
    l.map(|v| if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 })
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// At decay 0 every lineage's body is today's carcass: its body colour at `CARCASS_DARKEN`
/// (worked from the lineage's colour, not from the fade), on the same cells as with the fade
/// off, whatever the fade's knobs.
#[test]
fn a_fresh_body_draws_exactly_as_before_the_fade() {
    let world = stepped();
    let strong = RemainsLook { saturation_at_end: 0.0, grey_pull: 1.0, curve: 0.5, shrink: true, shrink_to: 0.3, ..RemainsLook::default() };
    for lineage in lineages() {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let r = body_at(&mut fauna, lineage, 0.0);
        let want = animal_colour(lineage).map(|c| c * CARCASS_DARKEN);
        let (off_cells, off) = stamp(&world, &fauna, &r, RemainsLook::OFF);
        assert_eq!(off, want, "{lineage:?}: the fade off is today's colour");
        for look in [RemainsLook::default(), strong] {
            let (cells, colour) = stamp(&world, &fauna, &r, look);
            assert_eq!(colour, want, "{lineage:?}: decay 0 under {look:?}");
            assert_eq!(cells, off_cells, "{lineage:?}: decay 0's cells under {look:?}");
        }
    }
}

/// As decay rises every lineage's colour comes closer to the grey (in sRGB-encoded values,
/// where the fade moves), never further, and ends closer than it began; with the whole pull
/// it ends on the grey. The default look and a full one.
#[test]
fn a_body_greys_steadily_with_decay() {
    let full = RemainsLook { saturation_at_end: 0.0, grey_pull: 1.0, ..RemainsLook::default() };
    for look in [RemainsLook::default(), full] {
        let grey = encoded(srgb_linear(look.grey_srgb));
        for lineage in lineages() {
            let mut last = f32::INFINITY;
            let mut first = None;
            for k in 0..=64 {
                let d = distance(encoded(carcass_colour(lineage, &look, f64::from(k) / 64.0)), grey);
                assert!(d <= last + 1e-5, "{lineage:?} under {look:?}: moved away from the grey at decay {k}/64 ({last} to {d})");
                first.get_or_insert(d);
                last = d;
            }
            assert!(last < first.unwrap() - 1e-3, "{lineage:?} under {look:?}: never greyed ({first:?} to {last})");
        }
        if look == full {
            for lineage in lineages() {
                let end = encoded(carcass_colour(lineage, &look, 1.0));
                assert!(distance(end, grey) < 1e-4, "{lineage:?}: the whole pull ends on the grey ({end:?})");
            }
        }
    }
}

/// The fade's saturation falls with decay toward the knob's share: with a neutral grey and
/// no pull, the colour's spread across its channels (in encoded values) shrinks steadily to
/// `saturation_at_end` of what it was.
#[test]
fn saturation_falls_to_the_share_left_at_the_end() {
    let look = RemainsLook { saturation_at_end: 0.25, grey_pull: 0.0, grey_srgb: 0x0080_8080, ..RemainsLook::default() };
    let spread = |c: [f32; 3]| c.iter().copied().fold(f32::MIN, f32::max) - c.iter().copied().fold(f32::MAX, f32::min);
    for lineage in lineages() {
        let start = spread(encoded(carcass_colour(lineage, &look, 0.0)));
        let mut last = start;
        for k in 1..=16 {
            let s = spread(encoded(carcass_colour(lineage, &look, f64::from(k) / 16.0)));
            assert!(s <= last + 1e-5, "{lineage:?}: saturation rose at decay {k}/16");
            last = s;
        }
        assert!((last - 0.25 * start).abs() < 2e-3, "{lineage:?}: {last} at the end, {start} fresh");
    }
}

/// Shrink off (the default): a fully decayed body covers the same cells as a fresh one.
#[test]
fn shrink_off_leaves_the_size_alone() {
    let world = stepped();
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(!RemainsLook::default().shrink, "shrink is off by default");
    let fresh = body_at(&mut fauna, Founder::Browser, 0.0);
    let rotten = Remains { rot: body_at(&mut fauna, Founder::Browser, 1.0).rot, ..fresh.clone() };
    let (a, _) = stamp(&world, &fauna, &fresh, RemainsLook::default());
    let (b, _) = stamp(&world, &fauna, &rotten, RemainsLook::default());
    assert_eq!(a, b);
}

/// Shrink on: a decayed body is drawn in (fewer cells, inside the fresh footprint), and every
/// cell still lies on the ground under it, across the step as well: never floating, never
/// sunk.
#[test]
fn shrink_draws_a_body_in_on_its_ground() {
    let world = stepped();
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let look = RemainsLook { shrink: true, shrink_to: 0.5, ..RemainsLook::default() };
    let fresh = body_at(&mut fauna, Founder::Browser, 0.0);
    let (whole, _) = stamp(&world, &fauna, &fresh, look);
    let mut last = whole.len();
    for decay in [0.5, 1.0] {
        let r = Remains { rot: body_at(&mut fauna, Founder::Browser, decay).rot, ..fresh.clone() };
        let (cells, _) = stamp(&world, &fauna, &r, look);
        assert!(!cells.is_empty() && cells.len() < last, "decay {decay}: {} cells after {last}", cells.len());
        last = cells.len();
        let columns: Vec<(i64, u32)> = whole.iter().map(|&(x, _, z)| (x, z)).collect();
        for &(x, y, z) in &cells {
            assert!(columns.contains(&(x, z)), "decay {decay}: ({x}, {z}) is outside the fresh footprint");
            assert!(view.is_solid(x, y as u32 - 1, z), "decay {decay}: ({x}, {y}, {z}) lies on the ground");
            assert!(!view.is_solid(x, y as u32, z), "decay {decay}: ({x}, {y}, {z}) is not in the ground");
        }
    }
    // At half the size the body is about half as long and wide: a quarter of the cells, give
    // or take the rounding up of each side to whole cells.
    let quarter = whole.len() as f64 / 4.0;
    assert!((last as f64) < 2.0 * quarter, "{last} cells at decay 1 of {} fresh", whole.len());
}
