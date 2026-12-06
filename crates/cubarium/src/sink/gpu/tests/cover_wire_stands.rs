//! COVER-WIRE-2: in a world without the ground-cover field, springturf, velvetpad and
//! stonecushion are stands. With `[render.meadow] cover_looks` on, each is drawn once, as its
//! cover brick: the encoder sends no plant instance for it (whole list and later versions),
//! the cover reader lists its face, and other plants draw as before. Off, every stand draws.
//! A hand-built plot with the repository's baked models; no device.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use super::super::feed::FieldDelta;
use super::*;
use cubarium_voxel::config::Topology;
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig};

const COVER: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];

/// A soil floor on rock, 32 x 6.
fn world() -> World {
    let c = Config { width: 32, height: 14, depth: 6, topology: Topology::Torus, ..Config::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for (y, material) in [(0, Material::Bedrock), (1, Material::Rock), (2, Material::Soil)] {
                w.apply(Command::SetMaterial { x, y, z, material });
            }
        }
    }
    w
}

/// A full-grown stand of `species` at column `x`, row 2.
fn seed(f: &mut Flora, w: &World, x: i64, species: Species) {
    let wood = f.config().species(species).wood_max;
    assert!(f.apply(w, FloraCommand::Seed { x, z: 2, species, wood }), "a soil face at x {x}");
}

fn encoder(w: &World, cover_looks: bool) -> Encoder {
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: w.config().clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    cfg.render.meadow.cover_looks = cover_looks;
    let lib = Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), w.config().voxel_m).unwrap());
    Encoder::new(&cfg, lib).unwrap()
}

/// The species of the instances live after `p`, applied in order.
fn species_drawn(p: &[&Encoded]) -> BTreeSet<Species> {
    let mut live: std::collections::BTreeMap<u32, u32> = Default::default();
    for e in p {
        for s in &e.removes {
            live.remove(s);
        }
        for u in &e.upserts {
            live.insert(u.slot, (u.bits >> SPECIES_SHIFT) & 0xFF);
        }
    }
    live.values().filter_map(|&i| Species::ALL.iter().copied().find(|s| s.index() as u32 == i)).collect()
}

/// The plot: one stand of each cover species and a bloomcrown, apart.
fn plot() -> (World, Flora, Fauna) {
    let w = world();
    let mut f = Flora::new(FloraConfig::default());
    assert!(!f.config().groundcover_field, "the default world has no cover field: the three are stands");
    for (x, s) in [(3, Species::Springturf), (9, Species::Velvetpad), (15, Species::Stonecushion), (22, Species::Bloomcrown)] {
        seed(&mut f, &w, x, s);
    }
    (w, f, Fauna::new(FaunaConfig::default()))
}

#[test]
fn switch_off_every_stand_draws_as_a_plant() {
    let (w, f, a) = plot();
    let mut e = encoder(&w, false);
    let whole = e.whole(&w.view(), f.view(), a.view(), FieldDelta::default(), 0.0);
    let drawn = species_drawn(&[&whole]);
    for s in COVER.into_iter().chain([Species::Bloomcrown]) {
        assert!(drawn.contains(&s), "{s:?} drawn as a plant with the switch off: {drawn:?}");
    }
}

#[test]
fn switch_on_the_cover_species_stands_draw_only_as_cover() {
    let (w, mut f, a) = plot();
    let mut e = encoder(&w, true);
    let whole = e.whole(&w.view(), f.view(), a.view(), FieldDelta::default(), 0.0);
    let drawn = species_drawn(&[&whole]);
    assert!(drawn.contains(&Species::Bloomcrown), "other plants still draw: {drawn:?}");
    for s in COVER {
        assert!(!drawn.contains(&s), "{s:?} has no plant instance with the cover looks on: {drawn:?}");
    }
    // The cover reader lists each of the three stands' faces, once.
    let faces = crate::voxel::cover_feed::read(&w.view(), f.view());
    let listed: Vec<Species> = faces.faces.iter().map(|c| c.face.species).collect();
    assert_eq!(listed.len(), 3, "one cover face a stand: {listed:?}");
    assert_eq!(listed.iter().copied().collect::<BTreeSet<_>>(), COVER.into_iter().collect(), "the three species' faces");

    // A later version: a new stand of each kind; the cover species still send no instance.
    for (x, s) in [(5, Species::Springturf), (12, Species::Velvetpad), (18, Species::Stonecushion), (27, Species::Bloomcrown)] {
        seed(&mut f, &w, x, s);
    }
    let next = e.encode(&w.view(), f.view(), a.view(), FieldDelta::default(), 1.0);
    let drawn = species_drawn(&[&whole, &next]);
    assert!(drawn.contains(&Species::Bloomcrown), "{drawn:?}");
    assert!(COVER.iter().all(|s| !drawn.contains(s)), "no cover species instance after a change: {drawn:?}");
    let bloom = |p: &Encoded| p.upserts.iter().filter(|u| (u.bits >> SPECIES_SHIFT) & 0xFF == Species::Bloomcrown.index() as u32).count();
    assert!(bloom(&next) >= 1, "the new bloomcrown went out in the later version");
}
