//! REMAINS-MODEL: a dead body is its lineage's own model lying on its side, faded with decay.
//!
//! Contract (the brief and the owner's decision, not the code): a dead body's figure is its
//! lineage's living model (the same cells); at decay 0 its colours are the living model's;
//! they move toward the grey, never away, as it decays, and its glow goes dark; nothing else
//! (no slab, no glyph) is drawn at any remaining fraction; its lowest point rests on the ground
//! its record lies on, walker or flier; a drag (a new place and heading) moves it. Nothing here
//! pins a cell count, a colour or a tuned number.
#![forbid(unsafe_code)]

use std::path::Path;

use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, World};
use cubarium_voxel_fauna::{Command, Fauna, FaunaConfig, Remains, StartingStores};
use cubarium_voxel_flora::Site;

use super::super::remains_look::RemainsLook;
use super::*;

const VOXEL_M: f64 = 0.125;

fn library() -> ModelLibrary {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/voxel-models");
    ModelLibrary::load(&root, VOXEL_M).expect("the baked library")
}

/// 64 × 24 × 48, soil to y 2 (ground top 3), with a block to y 6 (ground top 7) over
/// x 40..56, z 8..40.
fn ground() -> World {
    let c = WorldConfig { width: 64, height: 24, depth: 48, voxel_m: VOXEL_M, ..WorldConfig::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            let top = if (40..56).contains(&x) && (8..40).contains(&z) { 6 } else { 2 };
            for y in 0..=top {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The lineages that leave a body (a colony leaves none; RS-SEAMS: nor does the counted
/// rimling, which never has one).
fn lineages() -> impl Iterator<Item = Founder> {
    Founder::ALL.iter().copied().filter(|&f| f != Founder::Colony && !cubarium_voxel_fauna::FounderPhysiology::frozen(f).counted())
}

/// A grown dead body of `lineage` on the low ground at `(16, 2, 24)`, heading 0.7, at decay
/// `decay` (rot set so that its record reads it).
fn body(fauna: &mut Fauna, lineage: Founder, decay: f64) -> Remains {
    let id = fauna.lay_remains(Site { x: 16, y: 2, z: 24 }, lineage, 1.0, 0.7, VOXEL_M).expect("a body");
    let mut r = fauna.view().remains.iter().find(|r| r.id == id).cloned().expect("its record");
    r.body = fauna.config().founder(lineage).core.body_max;
    let spent = fauna.config().remains.spent_fraction;
    r.rot = -(1.0 - decay * (1.0 - spent)).ln();
    assert!((r.decay_fraction(&fauna.config().remains) - decay).abs() < 1e-9, "fixture: decay {decay}");
    r
}

/// The figures of `bodies` under `look`, into `models`.
fn figures(fauna: &Fauna, bodies: &[Remains], lib: &ModelLibrary, look: &RemainsLook, models: &mut FigureModels) -> Vec<Spec> {
    let fv = FaunaView { remains: bodies, ..fauna.view() };
    let mut out = Vec::new();
    remains_specs(&fv, Some(lib), VOXEL_M, look, true, models, &mut out);
    out
}

/// The one figure of body `r`.
fn figure(fauna: &Fauna, r: &Remains, lib: &ModelLibrary, look: &RemainsLook, models: &mut FigureModels) -> Spec {
    let mut out = figures(fauna, std::slice::from_ref(r), lib, look, models);
    assert_eq!(out.len(), 1, "one figure a body");
    out.pop().unwrap()
}

/// A living, healthy body of `lineage` of `r`'s size, on the ground, and its figure.
fn living(world: &World, r: &Remains, lineage: Founder, lib: &ModelLibrary, models: &mut FigureModels) -> Spec {
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        world,
        Command::IntroduceFounder { x: 8, z: 8, founder: lineage, stores: StartingStores::FULL, heading_rad: 0.0 }
    ));
    let mut a = *fauna.view().animals.last().expect("introduced");
    // Healthy: well fed (not starving at a small body's size) and unwounded.
    a.body = r.body;
    a.reserve = a.reserve.max(1.0);
    a.wound = 0.0;
    a.mobility.mode = MobilityMode::Ground;
    a.mobility.climb = None;
    let pair = [a];
    let fv = FaunaView { animals: &pair, ..fauna.view() };
    let view = world.view();
    let c = view.config;
    let mut grid = Animals::empty(c.width, c.height, c.depth);
    grid.set_emission(true);
    let mut out = Vec::new();
    specs(&grid, &view, fv, Some(lib), &Default::default(), models, &mut out);
    out.into_iter().find(|s| s.key == (a.id, 0)).expect("the living body's figure")
}

/// Every cube corner of figure `s` in the world, voxels.
fn corners(models: &FigureModels, s: &Spec) -> Vec<[f64; 3]> {
    let info = models.info(s.model);
    let ax = s.orient.axes();
    let mut out = Vec::new();
    for v in &models.voxels[info.first as usize..(info.first + info.count) as usize] {
        let o = v.offset().map(f64::from);
        for dx in [-0.5, 0.5] {
            for dy in [0.0, 1.0] {
                for dz in [-0.5, 0.5] {
                    let l = [o[0] + dx, o[1] + dy, o[2] + dz];
                    out.push([0, 1, 2].map(|i| s.pos[i] + ax[0][i] * l[0] + ax[1][i] * l[1] + ax[2][i] * l[2]));
                }
            }
        }
    }
    out
}

fn lowest(models: &FigureModels, s: &Spec) -> f64 {
    corners(models, s).iter().map(|p| p[1]).fold(f64::INFINITY, f64::min)
}

fn encoded(l: [f32; 3]) -> [f32; 3] {
    l.map(|v| if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 })
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// Every lineage's dead body is drawn with its living model (the same interned model, so the
/// same cells), and at decay 0 with exactly the living model's colours and glow, whatever the
/// fade's knobs.
#[test]
fn a_fresh_body_is_its_living_model_in_its_living_colours() {
    let lib = library();
    let world = ground();
    let strong = RemainsLook { saturation_at_end: 0.0, grey_pull: 1.0, curve: 0.5, glow_gone_at: 0.0, shrink: true, shrink_to: 0.3, ..RemainsLook::default() };
    for lineage in lineages() {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let r = body(&mut fauna, lineage, 0.0);
        let mut models = FigureModels::default();
        let alive = living(&world, &r, lineage, &lib, &mut models);
        for look in [RemainsLook::default(), strong] {
            let dead = figure(&fauna, &r, &lib, &look, &mut models);
            assert_eq!(dead.model, alive.model, "{lineage:?}: its living model");
            assert_eq!(dead.palette, alive.palette, "{lineage:?}: decay 0's colours under {look:?}");
            assert!(dead.clips.is_empty() && dead.pose.is_none(), "{lineage:?}: a still rest pose");
            assert_ne!(dead.key.0, r.id, "{lineage:?}: never its living animal's figure");
        }
    }
}

/// As decay rises each colour of every lineage's body comes closer to the grey (in encoded
/// values, where the fade moves), never further, and ends closer than it began; any glow is
/// gone from `glow_gone_at` on.
#[test]
fn a_body_greys_steadily_and_its_glow_goes_out() {
    let lib = library();
    let look = RemainsLook::default();
    let grey = encoded(crate::present::srgb_linear(look.grey_srgb));
    for lineage in lineages() {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let mut models = FigureModels::default();
        let bodies: Vec<Remains> = (0..=32).map(|k| body(&mut fauna, lineage, f64::from(k) / 32.0)).collect();
        let palettes: Vec<Vec<PaletteEntry>> = bodies.iter().map(|r| figure(&fauna, r, &lib, &look, &mut models).palette).collect();
        for p in 0..palettes[0].len() {
            let d: Vec<f32> = palettes.iter().map(|pal| distance(encoded(pal[p].base), grey)).collect();
            for k in 1..d.len() {
                assert!(d[k] <= d[k - 1] + 1e-5, "{lineage:?} paint {p}: moved away from the grey at {k}/32");
            }
            assert!(d[32] < d[0] - 1e-3, "{lineage:?} paint {p}: never greyed");
            for (k, pal) in palettes.iter().enumerate() {
                if k as f32 / 32.0 >= look.glow_gone_at {
                    assert!(pal[p].emit.is_none(), "{lineage:?} paint {p}: still glowing at {k}/32");
                }
            }
        }
    }
}

/// A glowing part (no baked animal material glows today: the mechanism, with an explicit
/// light) keeps its whole light at decay 0, dims without ever brightening, and is dark from
/// `glow_gone_at` on; the knob at 0 is dark from death.
#[test]
fn a_glowing_part_goes_dark_by_the_knob() {
    let light = Some([0.8, 0.5, 0.1]);
    let base = [0.2, 0.3, 0.4];
    for gone in [0.25, 0.6, 0.0] {
        let look = RemainsLook { glow_gone_at: gone, ..RemainsLook::default() };
        let (_, fresh) = super::super::remains_model::colours(&look, 0.0, base, light);
        assert_eq!(fresh, if gone > 0.0 { light } else { None }, "knob {gone}: decay 0");
        let mut last = fresh.map_or(0.0, |e| e[0]);
        for k in 1..=64 {
            let d = f64::from(k) / 64.0;
            let (_, e) = super::super::remains_model::colours(&look, d, base, light);
            let now = e.map_or(0.0, |e| e[0]);
            assert!(now <= last + 1e-6, "knob {gone}: brighter at decay {d}");
            if d >= f64::from(gone) + 1.0 / 64.0 {
                assert!(e.is_none(), "knob {gone}: still lit at decay {d}");
            }
            last = now;
        }
    }
}

/// Being eaten changes nothing in the drawing: at every remaining fraction, from whole to
/// none, a body is one figure of its model with the same colours, and stamped it is its
/// lying model's cells, never a slab or a glyph.
#[test]
fn no_slab_or_glyph_at_any_remaining_fraction() {
    let lib = library();
    let world = ground();
    let view = world.view();
    let c = view.config;
    let look = RemainsLook::default();
    for lineage in lineages() {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let whole = body(&mut fauna, lineage, 0.4);
        let mut models = FigureModels::default();
        let first = figure(&fauna, &whole, &lib, &look, &mut models);
        let cells = models.info(first.model).count as usize;
        for left in [1.0, 0.5, 0.2, 0.01, 0.0] {
            let mut r = whole.clone();
            r.held.organic = left * r.at_death.organic;
            let s = figure(&fauna, &r, &lib, &look, &mut models);
            assert_eq!((s.model, &s.palette, s.pos, s.orient), (first.model, &first.palette, first.pos, first.orient), "{lineage:?} at {left}");
            let mut grid = Animals::empty(c.width, c.height, c.depth);
            grid.rebuild(&view, None);
            let bodies = [r];
            grid.stamp_remains(&view, &FaunaView { remains: &bodies, ..fauna.view() }, Some(&lib));
            assert_eq!(grid.cells().count(), cells, "{lineage:?} at {left}: its model's cells, stamped");
        }
    }
}

/// Walker or flier, every lineage's body lies with its lowest point on the top of the face its
/// record lies on (never floating, never sunk), whatever height its record's pose kept (a
/// flier killed in the air), fresh or shrunk; stamped, its lowest cells sit on that ground.
#[test]
fn the_lowest_point_rests_on_the_bodys_ground() {
    let lib = library();
    let world = ground();
    let view = world.view();
    let c = view.config;
    let shrink = RemainsLook { shrink: true, shrink_to: 0.5, ..RemainsLook::default() };
    for lineage in lineages() {
        for decay in [0.0, 1.0] {
            let mut fauna = Fauna::new(FaunaConfig::placeholder());
            let mut r = body(&mut fauna, lineage, decay);
            r.pose.y_m = 2.0;
            for look in [RemainsLook::default(), shrink] {
                let mut models = FigureModels::default();
                let s = figure(&fauna, &r, &lib, &look, &mut models);
                let low = lowest(&models, &s);
                assert!((low - 3.0).abs() < 1e-9, "{lineage:?} at decay {decay} under {look:?}: lowest {low}");
                let mut grid = Animals::empty(c.width, c.height, c.depth);
                grid.rebuild(&view, None);
                let bodies = [r.clone()];
                grid.stamp_remains(&view, &FaunaView { remains: &bodies, ..fauna.view() }, Some(&lib));
                let ys: Vec<i64> = grid.cells().map(|(_, y, _)| i64::from(y)).collect();
                assert_eq!(ys.iter().min(), Some(&3), "{lineage:?} stamped under {look:?}");
            }
        }
    }
}

/// A drag moves the body: its record's new place, face and heading move its figure there,
/// turned to the new heading, lying on the new ground (the raised block, ground top 7).
#[test]
fn the_pose_follows_a_drag() {
    let lib = library();
    let look = RemainsLook::default();
    for lineage in lineages() {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let r = body(&mut fauna, lineage, 0.3);
        let mut models = FigureModels::default();
        let before = figure(&fauna, &r, &lib, &look, &mut models);
        let mut dragged = r.clone();
        dragged.site = Site { x: 48, y: 6, z: 24 };
        dragged.pose.x = 48.5 * VOXEL_M;
        dragged.pose.z = 24.5 * VOXEL_M;
        dragged.pose.heading_rad = -2.0;
        let after = figure(&fauna, &dragged, &lib, &look, &mut models);
        let count = |s: &Spec| models.info(s.model).count;
        assert_eq!(count(&after), count(&before), "{lineage:?}: the same body");
        assert!((lowest(&models, &after) - 7.0).abs() < 1e-9, "{lineage:?}: on the new ground");
        let ax = after.orient.axes();
        let want = [(-2.0f64).sin(), 0.0, (-2.0f64).cos()];
        assert!((0..3).all(|i| (ax[0][i] - want[i]).abs() < 1e-9), "{lineage:?}: forward along the new heading");
        let mid = |s: &Spec| {
            let k = corners(&models, s);
            let n = k.len() as f64;
            [k.iter().map(|p| p[0]).sum::<f64>() / n, k.iter().map(|p| p[2]).sum::<f64>() / n]
        };
        let (m0, m1) = (mid(&before), mid(&after));
        let moved = [m1[0] - m0[0], m1[1] - m0[1]];
        let wanted = [(dragged.pose.x - r.pose.x) / VOXEL_M, (dragged.pose.z - r.pose.z) / VOXEL_M];
        // The body's middle moves with its place, give or take its own turn about the anchor.
        let reach = corners(&models, &after).iter().map(|p| ((p[0] - m1[0]).powi(2) + (p[2] - m1[1]).powi(2)).sqrt()).fold(0.0, f64::max);
        assert!(
            ((moved[0] - wanted[0]).powi(2) + (moved[1] - wanted[1]).powi(2)).sqrt() <= reach,
            "{lineage:?}: moved {moved:?}, dragged {wanted:?}"
        );
    }
}

