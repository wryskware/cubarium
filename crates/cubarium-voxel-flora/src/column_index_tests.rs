//! Independent tests for `flora.column_index` (the per-column stand index,
//! `crate::columns`). The contract: `off`, `index` and `settle` give identical plant
//! results (stands with their sites, places, order and sizes; ground; ledgers) over any
//! sequence of plant steps; old configs without the field get `settle`; an unknown mode
//! is refused.
//!
//! The equivalence fixture is built by hand so the events the index must survive happen
//! inside one plant step, after the step's first full settling pass: several seed-bank
//! ticks per plant step and every banked site checked on each, so a site armed on one
//! tick sprouts on the next and is checked again on the ticks after. Then, within a step:
//! births in many slabs (including `x = 0` and `x = width - 1`, `z = 0` and
//! `z = depth - 1`), covers overtopped and removed by cover seeds, woody recruits beneath
//! short mats (taller at birth: an escape on a touched face), two-plant faces refusing a
//! third, and a shelf making columns that hold stands at two heights, interleaved with
//! other rows in their slab's order. Seeds are banked again later, so later steps repair
//! the index too. `off` is the reference: it is the old code path.
//!
//! No tuned number is pinned: every assertion is a mode-to-mode equality, a coverage
//! guard ("this happened at least once"), or the serde contract.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};

use crate::seeds::{add_cohort, package_of};
use crate::{ColumnIndex, Command, FaceLayer, Flora, FloraConfig, Ground, Site, Species, Trophic};

const W: u32 = 10;
const D: u32 = 12;
const VOXEL_M: f64 = 0.5;
/// The lower ground's support faces, and the shelf's.
const LOW: u32 = 2;
const SHELF: u32 = 5;
/// The shelf: in the last slab (the index's `start[width]` boundary) and an inner one.
const SHELF_XS: [u32; 2] = [4, W - 1];
const SHELF_ZS: std::ops::Range<u32> = 3..7;

fn soil(w: &mut World, x: i64, y: u32, z: u32) {
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
}

/// Soil at `y = 1..=2` everywhere at field capacity, and a one-voxel soil shelf at
/// `y = SHELF` over part of two slabs, so those columns have a support face at two heights.
fn world(topology: Topology) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 23,
        rain_m_per_s: 0.0,
        topology,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W as i64 {
            for y in 1..=LOW {
                soil(&mut w, x, y, z);
            }
        }
    }
    for &x in &SHELF_XS {
        for z in SHELF_ZS {
            soil(&mut w, i64::from(x), SHELF, z);
        }
    }
    w
}

fn covers(c: &FloraConfig) -> Vec<Species> {
    Species::ALL
        .iter()
        .copied()
        .filter(|&s| c.species(s).trophic == Trophic::Photo && c.species(s).ground_cover)
        .collect()
}

fn woody(c: &FloraConfig) -> Vec<Species> {
    Species::ALL
        .iter()
        .copied()
        .filter(|&s| c.species(s).trophic == Trophic::Photo && !c.species(s).ground_cover)
        .collect()
}

/// Permissive gates, no seed attrition, every site checked on every tick, arm-then-sprout,
/// several bank ticks per plant step, and covers that come up through any cover at once.
fn config(mode: ColumnIndex) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(VOXEL_M);
    c.column_index = mode;
    c.step_every = 4;
    c.seed_check_s = DT;
    c.sprout_after_arming = true;
    c.groundcover_field = false;
    for sp in Species::ALL {
        let sc = c.species_mut(sp);
        sc.seed_attrition_per_s = 0.0;
        sc.establish_water_min = 0.0;
        sc.establish_light_min = 0.0;
        sc.establish_saturated_max = 1.0;
    }
    for sp in covers(&c) {
        let sc = c.species_mut(sp);
        sc.overtop_per_check = 1.0;
        sc.overtop_covers = Vec::new();
        // Mats lower than any woody seedling: a woody recruit beneath one is taller at
        // birth and takes the face's top place in that tick's settling (an escape on a
        // touched face, after the step's first full pass).
        sc.crown_height_m = [0.02, 0.06];
    }
    c
}

/// `n` seeds of `species` banked on `site`, booked as seeded material.
fn bank(flora: &mut Flora, site: Site, species: Species, n: u64) {
    let sc = flora.config.species(species).clone();
    let organic = n as f64 * package_of(&sc);
    let mineral = sc.n_tissue * organic;
    let gi = match flora.ground.binary_search_by_key(&site, |g| g.site) {
        Ok(i) => i,
        Err(i) => {
            flora.ground.insert(i, Ground::new(site, 1.0));
            flora.ledger.seeded_mineral_in += 1.0;
            i
        }
    };
    let tick = flora.tick;
    add_cohort(&mut flora.ground[gi], species, organic, mineral, tick, &sc);
    flora.ledger.seeded_organic_in += organic;
    flora.ledger.seeded_mineral_in += mineral;
    flora.ledger.seeded_energy_in += sc.energy_density * organic;
    // The wheel is rebuilt from the banks on the next check.
    flora.bank_wheel.clear();
}

fn plant(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) {
    assert!(flora.apply(world, Command::SeedOnFace { site, species, wood }), "planted {species:?} on {site:?}");
}

fn beneath(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) {
    assert!(flora.apply(world, Command::SeedBeneath { site, species, wood }), "planted {species:?} beneath on {site:?}");
}

/// A deterministic choice from the site, so every mode builds the same fixture.
fn pick(x: u32, z: u32, salt: u32) -> u32 {
    (x.wrapping_mul(7) ^ z.wrapping_mul(13) ^ salt.wrapping_mul(29)).wrapping_add(x * z)
}

/// The founders: short mats on about half the low faces (every corner among them), tall
/// woody stands here and there to shade their neighbours, a few two-plant faces, a
/// fungus, and mats and trees on the shelf above low-face stands.
fn populate(flora: &mut Flora, world: &World) {
    let c = flora.config.clone();
    let (mats, trees) = (covers(&c), woody(&c));
    assert!(!mats.is_empty() && !trees.is_empty(), "the roster has covers and woody species");
    for x in 0..W {
        for z in 0..D {
            let site = Site { x, y: LOW, z };
            let corner = (x == 0 || x == W - 1) && (z == 0 || z == D - 1);
            match pick(x, z, 1) % 6 {
                _ if corner => {
                    let m = mats[(x + z) as usize % mats.len()];
                    plant(flora, world, site, m, c.species(m).alive_min * 1.5);
                }
                0 | 1 | 2 => {
                    let m = mats[pick(x, z, 2) as usize % mats.len()];
                    plant(flora, world, site, m, c.species(m).alive_min * 1.5);
                    if pick(x, z, 3) % 4 == 0 {
                        // A two-plant face: a woody recruit beneath the mat.
                        let t = trees[pick(x, z, 4) as usize % trees.len()];
                        beneath(flora, world, site, t, c.species(t).alive_min);
                    }
                }
                3 => {
                    let t = trees[pick(x, z, 5) as usize % trees.len()];
                    let sc = c.species(t);
                    plant(flora, world, site, t, sc.alive_min + 0.5 * (sc.wood_max - sc.alive_min));
                }
                _ => {}
            }
        }
    }
    for &x in &SHELF_XS {
        for z in SHELF_ZS {
            let site = Site { x, y: SHELF, z };
            if z % 2 == 0 {
                let m = mats[z as usize % mats.len()];
                plant(flora, world, site, m, c.species(m).alive_min * 1.5);
            } else {
                let t = trees[z as usize % trees.len()];
                plant(flora, world, site, t, c.species(t).alive_min * 2.0);
            }
        }
    }
    if c.species(Species::Glowcap).trophic != Trophic::Photo {
        let site = Site { x: 2, y: LOW, z: 5 };
        let wood = c.species(Species::Glowcap).alive_min * 2.0;
        // Accepted or refused alike in every mode; the fungus is a bonus layer.
        let _ = flora.apply(world, Command::SeedOnFace { site, species: Species::Glowcap, wood });
    }
}

/// Seeds on low faces chosen by `salt`, every corner and the shelf: on bare faces (births),
/// on mats (woody recruits beneath, covers overtopping), on two-plant faces (refused).
fn sow(flora: &mut Flora, salt: u32) {
    let c = flora.config.clone();
    let (mats, trees) = (covers(&c), woody(&c));
    let mut sites: Vec<Site> = Vec::new();
    for x in 0..W {
        for z in 0..D {
            let corner = (x == 0 || x == W - 1) && (z == 0 || z == D - 1);
            if corner || pick(x, z, salt) % 3 != 0 {
                sites.push(Site { x, y: LOW, z });
            }
        }
    }
    for &x in &SHELF_XS {
        for z in SHELF_ZS {
            sites.push(Site { x, y: SHELF, z });
        }
    }
    for site in sites {
        let k = pick(site.x, site.z, salt + 7);
        bank(flora, site, trees[k as usize % trees.len()], 3);
        if k % 2 == 0 {
            bank(flora, site, mats[(k / 2) as usize % mats.len()], 3);
        }
    }
}

fn fixture(topology: Topology, mode: ColumnIndex) -> (Flora, World) {
    let w = world(topology);
    let mut flora = Flora::new(config(mode));
    populate(&mut flora, &w);
    sow(&mut flora, 11);
    (flora, w)
}

/// Two adjacent covers go together, leaving no neighbours to bound their removal.
/// A third seed on bare soil changes the column offsets even after both replacements.
#[test]
fn indexed_seed_births_leave_no_column_repairs_for_the_next_slice() {
    use crate::columns::{ColumnSync, StandColumns};
    use crate::spread::{Active, SliceMap, StandEdits};

    let w = world(Topology::Torus);
    let mut flora = Flora::new(config(ColumnIndex::Settle));
    let (pad, turf) = (Species::Velvetpad, Species::Springturf);
    let wood = flora.config.species(pad).wood_max;
    for x in 1..=3 {
        let site = Site { x, y: LOW, z: 1 };
        if x < 3 {
            plant(&mut flora, &w, site, pad, wood);
        }
        bank(&mut flora, site, turf, 1);
    }
    let act = Active::slice(SliceMap::new(2, 0, w.config().wrap()), 0);
    flora.spread_edits = Some(StandEdits::new(&act, &flora.stands));
    let mut cols = StandColumns::for_step_reusing(flora.config.column_index, &flora.stands, W, D, None).unwrap();
    cols.sync = ColumnSync::Live;
    flora.tick = 2; // Arm on tick one, sprout on tick two.
    crate::seeds::seed_bank(&mut flora, &w, 2, &act, Some(&mut cols), 1);

    assert_eq!(flora.ledger.overtop_pairs[pad.index()][turf.index()], 2);
    assert_eq!(flora.ledger.seeds_germinated[turf.index()], 3);
    assert!(cols.is_fresh(&flora.stands));
    let dirty = &flora.spread_edits.as_ref().unwrap().dirty;
    assert!(dirty.is_empty(), "already repaired by the seed bank: {dirty:?}");
}

/// Every mode, in lockstep with `off`, tick by tick over several plant steps: the same
/// stands (sites, places, order, ids, every stock), the same ground (banks, arms, litter),
/// the same ledger and the same death log. Seeds are banked again before the fourth step
/// so the index is rebuilt and repaired against a list that has changed since the first.
#[test]
fn every_mode_matches_off_tick_by_tick_through_births_overtoppings_and_recruits() {
    let reach = crate::step::shade_reach(&config(ColumnIndex::Off), VOXEL_M);
    assert!(2 * reach + 1 < i64::from(D), "reach {reach}: the canopy's row gather must be exercised");
    for topology in [Topology::Ring, Topology::Torus] {
        let mut runs: Vec<(ColumnIndex, Flora, World)> = [ColumnIndex::Off, ColumnIndex::Index, ColumnIndex::Settle]
            .into_iter()
            .map(|m| {
                let (f, w) = fixture(topology, m);
                (m, f, w)
            })
            .collect();
        let founders = runs[0].1.ledger.births;
        // Escapes booked while planting the two-plant founders; any later ones are the
        // plant steps'.
        let planted_escapes: u64 = runs[0].1.ledger.escapes.iter().sum();
        assert_eq!(runs[0].1.stands, runs[2].1.stands, "{topology:?}: the fixtures differ before any step");
        let mut first_step_births = 0;
        for tick in 1..=32u64 {
            if tick == 13 {
                for (_, f, _) in runs.iter_mut() {
                    sow(f, 5);
                }
            }
            // The world's clock places the plant steps (`step_every`): without its tick the
            // plant clock would run a one-tick step every tick and never repair an index.
            for (_, f, w) in runs.iter_mut() {
                w.step();
                f.step_clocked(w, 1);
            }
            if tick < 4 {
                assert_eq!(runs[0].1.ledger.establishments, 0, "tick {tick}: a plant step ran before world tick 4");
            }
            if tick == 4 {
                // The first plant step (world tick 4, four bank ticks). Nothing was armed
                // before it, so each of its births is on a later bank tick than its first,
                // after the first full settling pass: through the repaired index and, in
                // `settle`, the touched-face settling.
                let l = &runs[0].1.ledger;
                first_step_births = l.establishments;
                assert!(
                    l.escapes.iter().sum::<u64>() > planted_escapes,
                    "{topology:?}: no recruit took its face's top place in the first plant step"
                );
            }
            let (reference, rest) = runs.split_first().expect("three runs");
            let off = &reference.1;
            for (mode, f, _) in rest {
                let at = format!("{topology:?} {mode:?} tick {tick}");
                assert_eq!(off.stands.len(), f.stands.len(), "{at}: stand count");
                for (k, (a, b)) in off.stands.iter().zip(&f.stands).enumerate() {
                    assert_eq!(a, b, "{at}: stand {k}");
                }
                assert_eq!(off.ground, f.ground, "{at}: ground");
                assert_eq!(off.ledger, f.ledger, "{at}: ledger");
                assert_eq!(off.death_log(), f.death_log(), "{at}: death log");
            }
        }

        // Coverage guards on the reference run: the events the index must survive happened.
        let off = &runs[0].1;
        let l = &off.ledger;
        assert!(first_step_births > 0, "{topology:?}: no germination in the first plant step");
        assert!(l.establishments > first_step_births, "{topology:?}: no germination after the reseeding");
        assert!(l.overtopped.iter().sum::<u64>() > 0, "{topology:?}: no cover was overtopped (no in-bank removal)");
        assert!(l.recruits.iter().sum::<u64>() > 0, "{topology:?}: no recruit came up beneath a cover");
        let born = |p: &dyn Fn(&Site) -> bool| off.stands.iter().any(|s| s.id >= founders && p(&s.site));
        assert!(born(&|s| s.x == 0), "{topology:?}: no birth in the first slab");
        assert!(born(&|s| s.x == W - 1), "{topology:?}: no birth in the last slab");
        assert!(born(&|s| s.z == 0 || s.z == D - 1), "{topology:?}: no birth on the z edge rows");
        assert!(born(&|s| s.y == SHELF), "{topology:?}: no birth on the shelf");
        let shelf_column_with_two_heights = SHELF_XS.iter().any(|&x| {
            SHELF_ZS.clone().any(|z| {
                let ys: std::collections::BTreeSet<u32> =
                    off.stands.iter().filter(|s| s.site.x == x && s.site.z == z).map(|s| s.site.y).collect();
                ys.len() >= 2
            })
        });
        assert!(shelf_column_with_two_heights, "{topology:?}: no column held stands at two heights");
        assert!(off.stands.iter().any(|s| s.place == FaceLayer::Under), "{topology:?}: no two-plant face left");
    }
}

/// The serde contract: a config written before the knob loads with `settle`; each mode
/// reads from its snake-case name; anything else is refused rather than defaulted.
#[test]
fn column_index_defaults_to_settle_reads_each_mode_and_refuses_unknown_names() {
    // An old config: the whole table with the field removed. (TOML, not JSON: the
    // defaults hold infinities, which JSON cannot carry.)
    let mut old = toml::Value::try_from(FloraConfig::default()).expect("serialises");
    let removed = old.as_table_mut().expect("a table").remove("column_index");
    assert!(removed.is_some(), "the field is written under the name `column_index`");
    let loaded: FloraConfig = old.clone().try_into().expect("an old config loads");
    assert_eq!(loaded.column_index, ColumnIndex::Settle);
    let empty: FloraConfig = toml::from_str("").expect("an empty [flora] table loads");
    assert_eq!(empty.column_index, ColumnIndex::Settle);

    for (name, mode) in [("off", ColumnIndex::Off), ("index", ColumnIndex::Index), ("settle", ColumnIndex::Settle)] {
        let c: FloraConfig = toml::from_str(&format!("column_index = \"{name}\"")).expect(name);
        assert_eq!(c.column_index, mode, "{name}");
        let mut v = old.clone();
        v.as_table_mut().expect("a table").insert("column_index".into(), toml::Value::from(name));
        let c: FloraConfig = v.try_into().expect(name);
        assert_eq!(c.column_index, mode, "{name} (whole table)");
    }
    for bad in ["fast", "Settle", "OFF", "", "on"] {
        assert!(
            toml::from_str::<FloraConfig>(&format!("column_index = \"{bad}\"")).is_err(),
            "{bad:?} must be refused"
        );
    }
    assert!(toml::from_str::<FloraConfig>("column_index = 1").is_err(), "a number is refused");
    assert!(toml::from_str::<FloraConfig>("column_indexx = \"off\"").is_err(), "a misspelt key is refused");
}
