//! **PLANT-THREADS: each threaded piece of the plant step gives its serial loop's result.**
//!
//! Every piece keeps its serial loop behind [`crate::step::serial_reference`] (tests only).
//! A case builds a small world made to stress one piece, runs it once on the serial loop and
//! once threaded at 1, 2 and 8 threads with the chunk floor at one item (so a few dozen items
//! split as a slice's thousands do), and compares the layer's saved bytes and the world's.
//! Nothing here pins a number: the expectation is the serial loop's own result.

use cubarium_voxel::{Material, Topology, World, fixture};

use crate::seeds::{Landing, landing, propagate_with};
use crate::spread::Active;
use crate::step::with_test_pieces;
use crate::{Dispersal, Flora, FloraConfig, Site, Species};

const THREADS: [usize; 3] = [1, 2, 8];

/// The layer as it would be saved, and the stands' order of deliveries (not saved).
fn saved(flora: &Flora) -> (Vec<u8>, String) {
    (crate::snapshot::encode(flora), format!("{:?}", flora.deliveries))
}

// ---------------------------------------------------------------------- propagate: spores

const CAP: Species = Species::Glowcap;

/// One row of soil faces at `y = 1` round a torus, dry, in daylight.
fn spore_floor(width: u32, depth: u32) -> World {
    let mut c = fixture::config(width, 8, depth, Topology::Torus);
    c.seed = 29;
    let w = fixture::shaped(c, |_, y, _| if y == 1 { Material::Soil } else { Material::Air });
    assert!(w.life_daylight() > 0.0);
    w
}

/// Glowcap as a spore species whose only closed gate is the substrate: a face passes once
/// one lost package (0.25 of litter) lies in its box of one column around. `tries` faces
/// are tried within `hop`.
fn spore_knobs(w: &World, hop: u32, tries: u32) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(w.config().voxel_m);
    c.groundcover_field = false;
    c.initial_mineral = 3.0;
    c.litter_energy_cap = 32.0;
    let s = c.species_mut(CAP);
    s.alive_min = 0.125;
    s.wood_max = 8.0;
    s.propagule_split = [0.5, 0.25, 0.25];
    s.propagule_rate = 0.0;
    s.donor_min = 0.25;
    s.energy_density = 8.0;
    s.seed_mass = 1;
    s.dispersal = Dispersal::Spores;
    s.clonal_share = 0.0;
    s.hop = hop;
    s.spore_tries = tries;
    s.rooting_depth = 1;
    s.rooting_radius = 1;
    s.substrate_reach_up_down = 0;
    s.substrate_required = true;
    s.establish_substrate_min = 0.125;
    s.establish_water_min = 0.0;
    s.establish_saturated_max = 1.0;
    s.establish_light_min = 0.0;
    s.establish_light_margin = 0.0;
    s.dark_spore_bias = 0.0;
    s.dark_sky_max = 0.0;
    s.dark_sky_full = 0.0;
    s.dark_establish_min = 0.0;
    s.drown_depth_m = 1.0;
    s.water_depth_min_m = 0.0;
    c
}

/// A grown glowcap on `(x, z)` holding one whole package to send.
fn spore_donor(f: &mut Flora, x: u32, z: u32) {
    let at = Site { x, y: 1, z };
    let mut s = crate::seeds::newborn_stand(&f.config, at, CAP);
    s.id = f.ledger.births;
    f.ledger.births += 1;
    s.wood = 4.0;
    s.parcel = crate::seeds::package_of(f.config.species(CAP));
    crate::step::provisioned_slot(&f.config, &mut f.ground, at, &mut f.ledger);
    f.stands.push(s);
    let Flora { config, stands, .. } = f;
    stands.sort_by_key(|s| config.stand_key(s));
}

/// Donors every third column of every row, the world's wrap between the last and the first.
fn spore_colony(w: &World, hop: u32, tries: u32) -> Flora {
    let mut f = Flora::new(spore_knobs(w, hop, tries));
    let c = w.config();
    for z in 0..c.depth {
        for x in (0..c.width).step_by(3) {
            spore_donor(&mut f, x, z);
        }
    }
    f
}

/// `ticks` sweeps of the whole layer, every donor's package made up again before each.
fn spore_run(start: &Flora, w: &World, ticks: u64, threads: usize, serial: bool) -> (Flora, Vec<(Vec<u8>, String)>) {
    let mut f = start.clone();
    let mut after = Vec::new();
    with_test_pieces(serial, 1, || {
        for _ in 0..ticks {
            f.tick += 1;
            let package = crate::seeds::package_of(f.config.species(CAP));
            for s in &mut f.stands {
                s.parcel = package;
            }
            propagate_with(&mut f, w, 1.0, threads, &Active::all(), None);
            after.push(saved(&f));
        }
    });
    (f, after)
}

/// A spore planned on the threads lands where the serial sweep lands it, when seeds lost
/// earlier in the same sweep open the substrate gate for later donors: next to each other,
/// across the wrap in x and in z.
#[test]
fn spores_planned_on_the_threads_land_where_the_serial_sweep_lands_them() {
    for (hop, tries) in [(1, 1), (2, 2), (3, 4)] {
        let w = spore_floor(12, 4);
        let start = spore_colony(&w, hop, tries);
        let (reference, want) = spore_run(&start, &w, 6, 1, true);
        // The case has what it is built for: seeds lost to litter and seeds banked.
        let slot = CAP.index();
        assert!(reference.ledger.seeds_lost[slot] > 0, "hop {hop}: no spore was lost to litter");
        assert!(reference.ledger.seeds_landed[slot] > 0, "hop {hop}: no spore found open ground");
        for threads in THREADS {
            let (_, got) = spore_run(&start, &w, 6, threads, false);
            for (tick, (a, b)) in want.iter().zip(&got).enumerate() {
                assert!(a == b, "hop {hop}, {threads} threads: the layer differs from the serial sweep's after sweep {}", tick + 1);
            }
        }
    }
}

/// The case above would pass with no check at all if no landing depended on the sweep's own
/// litter. It does: read off the ground as the sweep begins, at least one donor's landing is
/// not the one the serial sweep gives it.
#[test]
fn a_seed_lost_earlier_in_the_sweep_changes_a_later_spore_landing() {
    let w = spore_floor(12, 4);
    let start = spore_colony(&w, 1, 1);
    let mut differs = 0;
    let mut f = start.clone();
    for _ in 0..6 {
        f.tick += 1;
        let package = crate::seeds::package_of(f.config.species(CAP));
        for s in &mut f.stands {
            s.parcel = package;
        }
        // Every donor's landing against the ground before the sweep.
        let before: Vec<(u64, Landing)> = f
            .stands
            .iter()
            .map(|s| (s.id, landing(&w.view(), &f.ground, &f.config, f.config.species(CAP), s.site, s.wood, w.config().seed, f.tick)))
            .collect();
        let sent = f.deliveries.len();
        with_test_pieces(true, 1, || propagate_with(&mut f, &w, 1.0, 1, &Active::all(), None));
        // A donor whose spore was banked by the sweep though the ground before it refused it.
        for d in &f.deliveries[sent..] {
            let planned = before.iter().find(|(id, _)| *id == d.donor).map(|p| p.1);
            differs += usize::from(planned != Some(Landing::Bank(d.recipient)));
        }
    }
    assert!(differs > 0, "no landing in the case depends on litter lost earlier in its sweep");
}
