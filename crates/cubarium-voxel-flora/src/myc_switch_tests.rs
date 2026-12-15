//! MYC-SWITCH's own checks (package 4): rule 9 on bare ground, the one-off retirement of the
//! glowcap stands, and the schema 49 refusal. The independent tests are a separate pass.
//!
//! Fixture: an 8 x 8 torus at 0.125 m, two rows of wet soil on bedrock (faces at `y = 2`);
//! columns `x < 4` roofed with rock at `y = 5` (dark), the rest under open sky.

use crate::snapshot::{SCHEMA, decode_in_world, encode};
use crate::{Command, Deposit, DepositKind, Flora, FloraConfig, Site, Species};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const N: u32 = 8;
const V: f64 = 0.125;

fn world(roofed: bool) -> World {
    let mut w = World::empty(VoxelConfig { width: N, height: 8, depth: N, voxel_m: V, seed: 31, ..VoxelConfig::default() });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..N {
        for x in 0..i64::from(N) {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
            if roofed && x < 4 {
                w.apply(WorldCommand::SetMaterial { x, y: 5, z, material: Material::Rock });
            }
        }
    }
    w
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn books(f: &Flora) -> [f64; 3] {
    let v = f.view();
    [v.organic() - v.ledger.expected_organic(), v.mineral() - v.ledger.expected_mineral(), v.energy() - v.ledger.expected_energy()]
}

/// **Rule 9 on bare ground is what founding finds there.** On a world with nothing laid, the
/// bare-face test holds for some face exactly when `found_mycelium` founds a network: under
/// the rock roof it does, under open sky it does not.
#[test]
fn the_bare_ground_test_answers_whether_rule_9_founds() {
    for roofed in [true, false] {
        let w = world(roofed);
        let c = FloraConfig::for_voxel_size(V);
        let view = w.view();
        let any = (0..N).flat_map(|z| (0..N).map(move |x| site(x, z))).any(|s| crate::mycelium_founds_bare(&c, &view, s));
        let mut f = Flora::in_world(&w, c);
        let founded = f.found_mycelium(&w);
        assert_eq!(any, founded > 0, "roofed {roofed}: {founded} networks");
        assert_eq!(any, roofed, "fixture: only the roof makes dark faces");
        // Every face a network holds is a dark one: nothing else has capacity on bare ground.
        for g in f.view().ground.iter().filter(|g| g.myc > 0.0) {
            assert!(g.site.x < 4, "a network on a lit face {:?}", g.site);
        }
    }
}

/// **The retirement drops every glowcap stand and spore to the litter where it was, and the
/// books hold.** Two glowcap stands (one on a face a pad also holds) and two banked spores,
/// beside a plant that must stay: afterwards no glowcap stand or cohort is left, each face's
/// litter gained the organic matter and mineral that stood or lay on it, the pad is the same
/// stand, and the three books' residuals are where they were.
#[test]
fn retiring_the_glowcap_stands_drops_them_to_their_own_litter() {
    let w = world(true);
    let mut f = Flora::in_world(&w, FloraConfig::for_voxel_size(V));
    for x in 0..N {
        for z in 0..N {
            assert!(f.deposit(site(x, z), Deposit { kind: DepositKind::Litter, organic: 0.003, mineral: 6e-5, energy: 0.006 }));
        }
    }
    let wood = |f: &Flora, s: Species| f.config.species(s).wood_max;
    let glow = [site(1, 1), site(5, 5)];
    assert!(f.apply(&w, Command::SeedOnFace { site: site(5, 5), species: Species::Velvetpad, wood: wood(&f, Species::Velvetpad) }));
    for s in glow {
        assert!(f.apply(&w, Command::SeedOnFace { site: s, species: Species::Glowcap, wood: wood(&f, Species::Glowcap) }));
    }
    let sc = f.config.species(Species::Glowcap).clone();
    let spore = crate::seeds::package_of(&sc);
    let spores = [site(2, 6), site(1, 1)];
    for s in spores {
        assert!(f.deposit_seeds(s, Species::Glowcap, spore, sc.n_tissue * spore, sc.energy_density * spore));
    }
    let pad = f.view().stands.iter().find(|s| s.species == Species::Velvetpad).copied().expect("the pad");
    let before_books = books(&f);
    let at = |f: &Flora, s: Site| f.view().ground_at(s).map_or((0.0, 0.0), |g| (g.litter, g.litter_mineral));
    let mut want: Vec<(Site, f64, f64)> = Vec::new();
    for s in [site(1, 1), site(5, 5), site(2, 6)] {
        let (l, m) = at(&f, s);
        let stand = f.view().stands.iter().filter(|t| t.site == s && t.species == Species::Glowcap).map(|t| (t.material(), t.mineral)).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        let g = f.view().ground_at(s).unwrap();
        let banked: (f64, f64) = g.seeds.iter().filter(|c| c.species == Species::Glowcap).fold((0.0, 0.0), |a, c| (a.0 + c.organic, a.1 + c.mineral));
        want.push((s, l + stand.0 + banked.0, m + stand.1 + banked.1));
    }
    let organic_before = f.view().organic();

    let r = f.retire_glowcap_stands(&w);

    assert_eq!((r.stands, r.cohorts), (2, 2));
    let v = f.view();
    assert!(v.stands.iter().all(|s| s.species != Species::Glowcap), "no glowcap stand left");
    assert!(v.ground.iter().all(|g| g.seed_organic(Species::Glowcap) == 0.0 && g.sprouting_fungus.is_none()), "no glowcap cohort left");
    assert_eq!(v.stands.iter().find(|s| s.species == Species::Velvetpad).copied(), Some(pad), "the pad stays as it was");
    for (s, litter, mineral) in want {
        let (l, m) = at(&f, s);
        assert!((l - litter).abs() <= 1e-12 * litter.max(1.0), "{s:?}: litter {l} vs {litter}");
        assert!((m - mineral).abs() <= 1e-12 * mineral.max(1.0), "{s:?}: litter mineral {m} vs {mineral}");
    }
    assert!((f.view().organic() - organic_before).abs() <= 1e-12 * organic_before, "organic matter only moved");
    let after_books = books(&f);
    let stock = [f.view().organic(), f.view().mineral(), f.view().energy()];
    for k in 0..3 {
        assert!((after_books[k] - before_books[k]).abs() <= 1e-12 * stock[k].max(1.0), "book {k}: {before_books:?} -> {after_books:?}");
    }
}

/// **A schema 49 save is refused by name**: the message names both schemas and loads nothing.
#[test]
fn a_schema_49_flora_save_is_refused_by_name() {
    assert_eq!(SCHEMA, 50);
    let w = world(false);
    let f = Flora::in_world(&w, FloraConfig::for_voxel_size(V));
    let old = cubarium_voxel::statecodec::retag(&encode(&f), 49).expect("a named envelope");
    let err = format!("{:#}", decode_in_world(&old, &w).err().expect("a schema 49 save is refused"));
    assert!(err.contains("schema 49") && err.contains("schema 50"), "{err}");
}
