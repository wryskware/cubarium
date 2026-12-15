//! VINE-LITTER: a covered face that stops being eligible drops its leaf, runner, nectar and
//! fruit as litter on the ground under the air voxel in front of it, not out of the world
//! (WORKING_POLICY "Nothing leaves the world").
//!
//! The world: bedrock at `y = 0`, soil at `y = 1..=2`, a rock cliff `x = 6..16`,
//! `y = 1..=5` across three slabs, and a pit at `(5, 2, 2)` so the front column of the wall
//! on slab 2 falls past the soil's top to `(5, 1, 2)`, not to the vine's root at `(5, 2, 0)`.
//! The vine covers the wall's west faces at `y = 3` on all three slabs.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::{Face, FaceDir, Flora, FloraConfig, Site, VineSeed};

use super::prep;

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(WorldCommand::SetMaterial { x, y, z, material });
}

fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 24,
        height: 16,
        depth: 3,
        voxel_m: 0.25,
        seed: 11,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    for x in 0..24 {
        for z in 0..3 {
            for y in 1..=2 {
                set(&mut w, x, y, z, Material::Soil);
            }
        }
    }
    for x in 6..16 {
        for z in 0..3 {
            for y in 1..=5 {
                set(&mut w, x, y, z, Material::Rock);
            }
        }
    }
    set(&mut w, 5, 2, 2, Material::Air);
    w
}

/// Nothing in the layer moves but the vine's own faces: a fresh ground slot opens with no
/// mineral, and the litter's energy cap is above the vine's energy density, so neither
/// opens a booked inflow or outflow the totals would show.
fn config() -> FloraConfig {
    let mut c = FloraConfig { initial_mineral: 0.0, decomposition: 0.0, ..FloraConfig::default() };
    c.litter_energy_cap = 10.0 * c.latticevine.energy_density.max(1.0);
    c
}

/// A vine at the wall's foot on slab 0, covering `wf(3, z)` for every slab, after one prep
/// with nothing lost. Each face is given nectar and fruit so every part of its matter counts.
fn covered(w: &World) -> Flora {
    let mut flora = Flora::new(config());
    let id = flora
        .seed_vine(w, VineSeed { root: Site { x: 5, y: 2, z: 0 }, first: wf(3, 0), reserve: 1.0, lineage: None })
        .expect("fixture: founder on the wall's foot");
    for z in 1..3 {
        assert!(flora.cover_face(w, id, wf(3, z), 0.7), "fixture: {:?} refused", wf(3, z));
    }
    for (k, cf) in flora.cover.faces.iter_mut().enumerate() {
        cf.nectar = 0.01 * (k + 1) as f64;
        cf.fruit = 0.02 * (k + 1) as f64;
    }
    prep(&mut flora, w);
    assert_eq!(flora.cover.faces.len(), 3, "fixture: every face kept by the first prep");
    assert_eq!(flora.ledger.vine_faces_lost, 0);
    flora
}

/// A face's matter as configured: leafiness × leaf mass, one runner, its nectar and fruit.
fn matter(flora: &Flora, f: Face) -> f64 {
    let vc = &flora.config.latticevine;
    let cf = flora.view().cover.face(f).copied().expect("covered");
    cf.leafiness * vc.leaf_mass + vc.runner_mass + cf.nectar + cf.fruit
}

fn litter_at(flora: &Flora, s: Site) -> (f64, f64) {
    flora.ground.iter().find(|g| g.site == s).map_or((0.0, 0.0), |g| (g.litter, g.litter_energy))
}

struct Totals {
    organic: f64,
    mineral: f64,
    energy: f64,
    removed: (f64, f64, f64),
    vine_litter: f64,
}

fn totals(flora: &Flora) -> Totals {
    let v = flora.view();
    let l = &flora.ledger;
    Totals {
        organic: v.organic(),
        mineral: v.mineral(),
        energy: v.energy(),
        removed: (l.removed_organic_out, l.removed_mineral_out, l.removed_energy_out),
        vine_litter: l.vine_litter,
    }
}

fn close(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() <= 1e-12 * (1.0 + a.abs().max(b.abs())), "{what}: {a} vs {b}");
}

/// The world's totals unchanged, nothing booked removed, and `drops` (face, site) each put
/// exactly the face's matter into the litter at the site, at the vine's energy density.
fn check(before: &Totals, flora: &Flora, drops: &[(Face, Site, f64, (f64, f64))], label: &str) {
    let after = totals(flora);
    close(after.organic, before.organic, &format!("{label}: organic"));
    close(after.mineral, before.mineral, &format!("{label}: mineral"));
    close(after.energy, before.energy, &format!("{label}: energy"));
    assert_eq!(after.removed, before.removed, "{label}: nothing booked out of the world");
    let e = flora.config.latticevine.energy_density;
    let mut sum = 0.0;
    for &(f, site, organic, (l0, le0)) in drops {
        assert!(flora.view().cover.face(f).is_none(), "{label}: {f:?} dropped");
        let (l, le) = litter_at(flora, site);
        close(l - l0, organic, &format!("{label}: litter at {site:?} from {f:?}"));
        close(le - le0, e * organic, &format!("{label}: litter energy at {site:?}"));
        sum += organic;
    }
    close(after.vine_litter - before.vine_litter, sum, &format!("{label}: booked as vine litter"));
}

#[test]
fn a_face_dug_out_drops_its_matter_as_litter_down_its_front_column() {
    let mut w = world();
    let mut flora = covered(&w);
    let lost = wf(3, 2);
    let site = Site { x: 5, y: 1, z: 2 };
    let organic = matter(&flora, lost);
    let before = totals(&flora);
    let pre = litter_at(&flora, site);
    // Dig the face's own voxel out: the face is gone with it.
    set(&mut w, 6, 3, 2, Material::Air);
    prep(&mut flora, &w);
    assert_eq!(flora.ledger.vine_faces_lost, 1, "only the dug face is lost");
    check(&before, &flora, &[(lost, site, organic, pre)], "dig");
}

#[test]
fn a_face_the_holding_angle_takes_drops_its_matter_as_litter() {
    let mut w = world();
    let mut flora = covered(&w);
    // Each face's litter falls down its front column: the foot on slabs 0 and 1 (the first
    // of them the root's own site), and into the pit on slab 2.
    let drops: Vec<(Face, Site, f64, (f64, f64))> = [(0, 2), (1, 2), (2, 1)]
        .into_iter()
        .map(|(z, y)| {
            let site = Site { x: 5, y, z };
            (wf(3, z), site, matter(&flora, wf(3, z)), litter_at(&flora, site))
        })
        .collect();
    let steepest = (0..3)
        .map(|z| w.view().ground_slope_deg(6, 3, z, FaceDir::NegX.offset()).expect("a slope"))
        .fold(0.0_f64, f64::max);
    let before = totals(&flora);
    w.set_loaded_knob("world.soil_hold_deg", cubarium_voxel::registry::toml::Value::Float(steepest + 0.5))
        .expect("the holding angle changes on a loaded world");
    prep(&mut flora, &w);
    assert_eq!(flora.ledger.vine_faces_lost, 3, "every face is soil's now");
    check(&before, &flora, &drops, "holding angle");
}
