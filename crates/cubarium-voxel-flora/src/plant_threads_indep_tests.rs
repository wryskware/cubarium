//! **PLANT-THREADS-TESTS: independent tests that the threaded plant slice leaves what the
//! serial loops leave.**
//!
//! The law (the package's brief): the plants, litter, ledger and saved bytes after a threaded
//! slice are exactly the serial loops' — at 1, 2 and 8 threads, with the chunk floors at one
//! item and at their real sizes. Every threaded arm here is held to the serial reference
//! ([`crate::step::serial_reference`]), never only to another thread count. Beside that, each
//! fixture's own outcome is worked out by hand from the rules (where a spore lands, which vine
//! roots which sister, who takes a contested bare face) and asserted on the reference, so a
//! reference that went wrong with the threaded code would not pass either.

use cubarium_voxel::{Command as WorldCommand, Material, Topology, World, fixture};

use crate::plant_threads_worlds::{Snap, big_world, dominant_world, slices_world, snap, tick, trench_world};
use crate::seeds::propagate_with;
use crate::spread::Active;
use crate::step::with_test_pieces;
use crate::{Dispersal, Face, FaceDir, Flora, FloraConfig, Site, Species, Trophic};

/// How the threaded pieces run: their serial loops, threaded with every chunk floor at one
/// item, or threaded with the real floors.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Serial,
    Floor1,
    Real,
}

fn under<R>(mode: Mode, f: impl FnOnce() -> R) -> R {
    match mode {
        Mode::Serial => with_test_pieces(true, 1, f),
        Mode::Floor1 => with_test_pieces(false, 1, f),
        Mode::Real => f(),
    }
}

// =================================================================== propagate: the reach

const CAP: Species = Species::Glowcap;

/// A world of single columns: soil at `y = 1` on the listed `(x, z)`, a built stone wall
/// there everywhere else (a built top is no landing, so those columns are never tried), a
/// rock roof at `y = 3` over the listed roofed columns.
fn line_world(topology: Topology, width: u32, depth: u32, soil: &[(u32, u32)], roofs: &[(u32, u32)]) -> World {
    let mut c = fixture::config(width, 8, depth, topology);
    c.soil_hold_deg = 0.0;
    c.seed = 31;
    fixture::shaped(c, |x, y, z| match y {
        1 if soil.contains(&(x, z)) => Material::Soil,
        1 => Material::StoneWall,
        3 if roofs.contains(&(x, z)) => Material::Rock,
        _ => Material::Air,
    })
}

/// Glowcap as a spore saprotroph whose only closed gate is the substrate: a face passes once
/// one lost package (0.25 of litter) lies in its mycelium box of `radius` columns, read on
/// its own row only. Up to 400 columns are tried within `hop` (enough that every reachable
/// column is tried). `dark`: spores favour the dark, and a floor under a roof is a candidate.
fn spore_config(w: &World, hop: u32, radius: u32, dark: bool) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(w.config().voxel_m);
    c.groundcover_field = false;
    c.initial_mineral = 3.0;
    c.litter_energy_cap = 32.0;
    let s = c.species_mut(CAP);
    s.trophic = Trophic::Saprotroph;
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
    s.spore_tries = 400;
    s.rooting_depth = 1;
    s.rooting_radius = radius;
    s.substrate_reach_up_down = 0;
    s.substrate_required = true;
    s.establish_substrate_min = 0.125;
    s.establish_water_min = 0.0;
    s.establish_saturated_max = 1.0;
    s.establish_light_min = 0.0;
    s.establish_light_margin = 0.0;
    s.dark_damp = 0.0;
    s.dark_establish_min = 0.0;
    (s.dark_spore_bias, s.dark_sky_max, s.dark_sky_full) = if dark { (4.0, 1.0, 0.0) } else { (0.0, 0.0, 0.0) };
    s.drown_depth_m = 1.0;
    s.water_depth_min_m = 0.0;
    c
}

/// A grown spore donor on `(x, 1, z)` holding one whole package.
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

/// One hand-built sweep. Donors send in site order (x first). `banked`: each donor column's
/// spore and the site it must bank on; `lost`: the sites that must hold one lost package of
/// litter. Nothing else may land.
struct SporeCase {
    name: &'static str,
    topology: Topology,
    width: u32,
    depth: u32,
    hop: u32,
    radius: u32,
    dark: bool,
    soil: &'static [(u32, u32)],
    roofs: &'static [(u32, u32)],
    donors: &'static [(u32, u32)],
    banked: &'static [((u32, u32), Site)],
    lost: &'static [Site],
}

const fn at(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// Worked by hand (`reach = hop + radius` columns: a spore tries a column within `hop`, and
/// that column's gate reads litter within `radius` of it):
/// - **at the reach**: A (x 7) can only try x 8, finds no litter, and loses its spore there.
///   B (x 10) can only try x 9, whose box (8..=10) holds that litter now: B's spore banks on
///   x 9. Before the sweep x 9 failed, so B's landing must be read again: A's litter fell
///   exactly `reach` = 2 columns from B.
/// - **one past the reach**: the same with A one column further off: x 9's box (8..=10)
///   misses A's litter on x 7, so B's spore is lost on x 9 too.
/// - **a chain at radius 2**: A loses on x 7; B (x 10, trying x 9 and x 11) banks on x 9
///   (box 7..=11 holds x 7's litter; x 11's box 9..=13 does not); C (x 12) can only try
///   x 11, whose box 9..=13 holds no litter because B's spore banked rather than fell: C's
///   spore is lost on x 11. A sweep that took B's stale landing (lost on x 9 or x 11) would
///   bank C's.
/// - **hop 2**: A (x 5) can only reach x 7; B (x 10) only x 8, whose box (7..=9) holds it.
/// - **across a torus's wrap**: B (x 10) tries x 11, whose box (9..=13, i.e. 9, 10, 11, 0,
///   1) holds the litter A (x 2) lost on x 1, three columns from B the short way round. Only
///   row z 0 has soil; the world is four rows deep (a torus's least) and wraps in z, so a box
///   five rows deep meets row z 0 twice (deduplicated).
/// - **against a ring's z wall**: the case along z in a world one column wide (every box
///   wider than the world in x): A on the wall row z 0 can only try z 1 (z -1 is outside);
///   B (z 4) tries z 3, whose box (z 1..=5) holds that litter.
/// - **dark spores under a roof**: as "at the reach", but x 9 is roofed: its top (the roof,
///   y 3) reads no litter on its own row; the floor under the roof (y 1), dark, does once A
///   has lost on x 8, so B's spore banks on the floor.
const SPORE_CASES: &[SporeCase] = &[
    SporeCase {
        name: "at the reach",
        topology: Topology::Ring,
        width: 16,
        depth: 1,
        hop: 1,
        radius: 1,
        dark: false,
        soil: &[(7, 0), (8, 0), (9, 0), (10, 0)],
        roofs: &[],
        donors: &[(7, 0), (10, 0)],
        banked: &[((10, 0), at(9, 1, 0))],
        lost: &[at(8, 1, 0)],
    },
    SporeCase {
        name: "one past the reach",
        topology: Topology::Ring,
        width: 16,
        depth: 1,
        hop: 1,
        radius: 1,
        dark: false,
        soil: &[(6, 0), (7, 0), (9, 0), (10, 0)],
        roofs: &[],
        donors: &[(6, 0), (10, 0)],
        banked: &[],
        lost: &[at(7, 1, 0), at(9, 1, 0)],
    },
    SporeCase {
        name: "a chain at radius 2",
        topology: Topology::Ring,
        width: 16,
        depth: 1,
        hop: 1,
        radius: 2,
        dark: false,
        soil: &[(6, 0), (7, 0), (9, 0), (10, 0), (11, 0), (12, 0)],
        roofs: &[],
        donors: &[(6, 0), (10, 0), (12, 0)],
        banked: &[((10, 0), at(9, 1, 0))],
        lost: &[at(7, 1, 0), at(11, 1, 0)],
    },
    SporeCase {
        name: "hop 2",
        topology: Topology::Ring,
        width: 16,
        depth: 1,
        hop: 2,
        radius: 1,
        dark: false,
        soil: &[(5, 0), (7, 0), (8, 0), (10, 0)],
        roofs: &[],
        donors: &[(5, 0), (10, 0)],
        banked: &[((10, 0), at(8, 1, 0))],
        lost: &[at(7, 1, 0)],
    },
    SporeCase {
        name: "across a torus's wrap",
        topology: Topology::Torus,
        width: 12,
        depth: 4,
        hop: 1,
        radius: 2,
        dark: false,
        soil: &[(1, 0), (2, 0), (10, 0), (11, 0)],
        roofs: &[],
        donors: &[(2, 0), (10, 0)],
        banked: &[((10, 0), at(11, 1, 0))],
        lost: &[at(1, 1, 0)],
    },
    SporeCase {
        name: "against a ring's z wall",
        topology: Topology::Ring,
        width: 1,
        depth: 8,
        hop: 1,
        radius: 2,
        dark: false,
        soil: &[(0, 0), (0, 1), (0, 3), (0, 4)],
        roofs: &[],
        donors: &[(0, 0), (0, 4)],
        banked: &[((0, 4), at(0, 1, 3))],
        lost: &[at(0, 1, 1)],
    },
    SporeCase {
        name: "dark spores under a roof",
        topology: Topology::Ring,
        width: 16,
        depth: 1,
        hop: 1,
        radius: 1,
        dark: true,
        soil: &[(7, 0), (8, 0), (9, 0), (10, 0)],
        roofs: &[(9, 0)],
        donors: &[(7, 0), (10, 0)],
        banked: &[((10, 0), at(9, 1, 0))],
        lost: &[at(8, 1, 0)],
    },
];

/// One sweep of `case` on `threads` in `mode`: the layer afterwards, and what is compared (its
/// saved bytes, its receipts and its ledger).
fn spore_sweep(case: &SporeCase, mode: Mode, threads: usize) -> (Flora, (Vec<u8>, String)) {
    let w = line_world(case.topology, case.width, case.depth, case.soil, case.roofs);
    let mut f = Flora::new(spore_config(&w, case.hop, case.radius, case.dark));
    for &(x, z) in case.donors {
        spore_donor(&mut f, x, z);
    }
    f.tick = 1;
    under(mode, || propagate_with(&mut f, &w, crate::step::BodyTime::Fixed(1.0), u64::MAX, threads, &Active::all(), None));
    let out = (crate::snapshot::encode(&f), format!("{:?} {:?}", f.deliveries, f.ledger));
    (f, out)
}

/// **A spore landing read ahead of the sweep is the sweep's own** wherever a seed lost
/// earlier in the sweep could change it: litter at exactly the reach and one past it, a
/// radius of 2, hop 2, a torus's wrap, a ring's z wall in a world narrower than the box,
/// dark spores on a floor under a roof, and a chain where the second donor's real landing
/// decides the third's. The hand-worked outcome on the serial sweep, then every threaded arm
/// equal to it.
#[test]
#[ignore = "MYC-CLEAN: glowcap stands removed"]
fn spore_landings_read_ahead_are_read_again_when_a_seed_fell_within_reach() {
    let package = {
        let w = line_world(Topology::Ring, 4, 1, &[], &[]);
        crate::seeds::package_of(spore_config(&w, 1, 1, false).species(CAP))
    };
    for case in SPORE_CASES {
        let name = case.name;
        let (reference, want) = spore_sweep(case, Mode::Serial, 1);
        // The hand-worked outcome.
        let id_at = |(x, z): (u32, u32)| reference.stands.iter().find(|s| s.site == at(x, 1, z)).expect("a donor").id;
        assert_eq!(reference.deliveries.len(), case.banked.len(), "{name}: spores banked: {:?}", reference.deliveries);
        for &(donor, site) in case.banked {
            assert!(
                reference.deliveries.iter().any(|d| d.donor == id_at(donor) && d.recipient == site),
                "{name}: the donor on {donor:?} did not bank its spore on {site:?}: {:?}",
                reference.deliveries
            );
        }
        assert_eq!(reference.ledger.seeds_lost[CAP.index()], case.lost.len() as u64, "{name}: spores lost");
        for &site in case.lost {
            let g = reference.ground.iter().find(|g| g.site == site);
            assert!(g.is_some_and(|g| g.litter == package), "{name}: no lost package on {site:?}");
        }
        for (mode, threads) in [(Mode::Floor1, 1), (Mode::Floor1, 2), (Mode::Floor1, 8), (Mode::Real, 1), (Mode::Real, 8)] {
            let (_, got) = spore_sweep(case, mode, threads);
            assert!(got == want, "{name}, {mode:?} at {threads} threads: the sweep differs from the serial sweep's\n serial {}\n thread {}", want.1, got.1);
        }
    }
}

// ======================================================================= whole-step runs

/// What a run does between ticks: save and load the world and the layer after tick
/// `reload`; dig out the voxel at `dig.1` after tick `dig.0`; clone both after tick `clone`
/// and step the clone beside the original from then on.
#[derive(Clone, Copy, Default)]
struct Events {
    reload: Option<u32>,
    dig: Option<(u32, (i64, u32, u32))>,
    clone: Option<u32>,
}

/// A world run `ticks` ticks on `threads` in `mode`: each tick's [`Snap`], the clone's after
/// each of its ticks, and the layer at the end.
fn drive((mut world, mut flora): (World, Flora), planned: bool, threads: usize, mode: Mode, ticks: u32, ev: Events) -> (Flora, Vec<Snap>, Vec<Snap>) {
    let (mut after, mut twin_after) = (Vec::new(), Vec::new());
    under(mode, || {
        let mut twin: Option<(World, Flora)> = None;
        for t in 1..=ticks {
            tick(&mut flora, &mut world, planned, threads);
            after.push(snap(&flora, &world));
            if let Some((tw, tf)) = twin.as_mut() {
                tick(tf, tw, planned, threads);
                twin_after.push(snap(tf, tw));
            }
            if ev.reload == Some(t) {
                world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("the world loads");
                flora = crate::snapshot::decode_in_world(&crate::snapshot::encode(&flora), &world).expect("the layer loads");
            }
            if let Some((when, (x, y, z))) = ev.dig
                && when == t
            {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
            }
            if ev.clone == Some(t) {
                twin = Some((world.clone(), flora.clone()));
            }
        }
    });
    (flora, after, twin_after)
}

/// `got` equal to `want` after every tick (the twin's from tick `from + 1`).
fn same(label: &str, want: &[Snap], got: &[Snap], from: usize) {
    assert_eq!(got.len() + from, want.len(), "{label}: ticks run");
    for (t, (a, b)) in want[from..].iter().zip(got).enumerate() {
        let t = t + from + 1;
        assert!(a.0 == b.0, "{label}: the plants differ from the serial loops' after tick {t}");
        assert!(a.1 == b.1, "{label}: the world differs from the serial loops' after tick {t}");
        assert!(a.2 == b.2, "{label}: the ledger differs from the serial loops' after tick {t}\n serial {}\n thread {}", a.2, b.2);
    }
}

// ============================================================ the vines' spread: sisters

/// The roots of the vines standing.
fn roots(f: &Flora) -> Vec<Site> {
    f.cover.vines().iter().map(|v| v.root).collect()
}

/// **Two vines planning one sister site root two sisters, as the serial turns do**
/// ([`trench_world`]): A and B both find (12, 2, 5) first; A's turn roots it, so B's plan is
/// stale and B must search again and root at (9, 2, 5); C roots at (15, 2, 5). Worked by hand
/// on the serial reference, at the first spread check; then every threaded arm equal to it
/// tick by tick, the faces flowering and dropping beads over the trench floor both walls'
/// vines share.
#[test]
fn two_vines_planning_one_sister_site_root_two_sisters_as_the_serial_turns_do() {
    let ticks = 40;
    let (reference, want, _) = drive(trench_world(true), false, 1, Mode::Serial, ticks, Events::default());
    // The first tick with a sister: three at once, where the hand says.
    let (mut world, mut flora) = trench_world(true);
    let before = roots(&flora);
    let mut seen = false;
    with_test_pieces(true, 1, || {
        for _ in 0..ticks {
            tick(&mut flora, &mut world, false, 1);
            if flora.ledger.vine_sisters > 0 {
                let new: Vec<Site> = roots(&flora).into_iter().filter(|r| !before.contains(r)).collect();
                assert_eq!(flora.ledger.vine_sisters, 3, "sisters at the first spread check: {new:?}");
                for site in [at(12, 2, 5), at(9, 2, 5), at(15, 2, 5)] {
                    assert!(new.contains(&site), "no sister rooted on {site:?}: {new:?}");
                }
                seen = true;
                break;
            }
        }
    });
    assert!(seen, "fixture: no sister rooted in {ticks} ticks");
    assert!(reference.ledger.crops_set[0] + reference.ledger.crops_set[1] > 0, "fixture: no flower set fruit");
    assert!(reference.ledger.vine_litter > 0.0, "fixture: no vine litter fell");
    for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8), (Mode::Floor1, 1), (Mode::Real, 8)] {
        let (_, got, _) = drive(trench_world(true), false, threads, mode, ticks, Events::default());
        same(&format!("trench, {mode:?} at {threads} threads"), &want, &got, 0);
    }
}

/// **Two vines planning one bare face**: A's cover ends at x 12 and C's begins at x 14 on
/// the same wall, so both plan (13, 3, 4) (sisters priced out). A's turn comes first and
/// takes it; C passes it over. Worked by hand on the reference at the first spread; then the
/// threaded arms equal to it.
#[test]
fn a_bare_face_two_vines_plan_goes_to_the_vine_whose_turn_comes_first() {
    let ticks = 12;
    let (_, want, _) = drive(trench_world(false), false, 1, Mode::Serial, ticks, Events::default());
    let (mut world, mut flora) = trench_world(false);
    let ids: Vec<_> = flora.cover.vines().iter().map(|v| v.id).collect();
    let contested = Face::new(13, 3, 4, FaceDir::PosZ);
    with_test_pieces(true, 1, || {
        for _ in 0..ticks {
            tick(&mut flora, &mut world, false, 1);
            if flora.ledger.vine_faces_spread > 0 {
                break;
            }
        }
    });
    let owner = flora.cover.faces().iter().find(|f| f.face == contested).map(|f| f.owner);
    assert_eq!(owner, Some(ids[0]), "the face both vines planned is A's after the first spread");
    for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8), (Mode::Real, 8)] {
        let (_, got, _) = drive(trench_world(false), false, threads, mode, ticks, Events::default());
        same(&format!("bare face, {mode:?} at {threads} threads"), &want, &got, 0);
    }
}

// ============================================================== the whole step, at scale

/// The vines' total `drank_m3` after the big world's first plant step at `transpiration`.
fn big_drink(transpiration: f64) -> f64 {
    let (mut world, mut flora) = big_world();
    flora.config.latticevine.transpiration_m3_per_s = transpiration;
    with_test_pieces(true, 1, || {
        while flora.cover.vines().iter().all(|v| v.drank_m3 == 0.0) && flora.tick < 8 {
            tick(&mut flora, &mut world, false, 1);
        }
    });
    flora.cover.vines().iter().map(|v| v.drank_m3).sum()
}

/// **Past every real chunk floor, the threaded step is the serial loops' step**
/// ([`big_world`]): chained and overlapped, the real floors at 1, 2 and 8 threads and the
/// floor of one at 8, against the serial reference after every tick. The vines ask more than
/// the soil holds: doubling their transpiration does not come near doubling what they drink
/// (a supply-bound drink), so the settle's shares decide every credit.
#[test]
fn past_every_real_chunk_floor_the_threaded_step_is_the_serial_loops_step() {
    let (one, two) = (big_drink(50.0), big_drink(100.0));
    assert!(one > 0.0 && two < 1.5 * one, "fixture: the vines' drink is not bound by the water: {one} then {two} at twice the transpiration");
    let ticks = 12;
    for planned in [false, true] {
        let label = if planned { "overlapped" } else { "chained" };
        let (reference, want, _) = drive(big_world(), planned, 1, Mode::Serial, ticks, Events::default());
        let l = &reference.ledger;
        assert!(l.vine_faces_spread > 0, "{label}: fixture: no vine spread");
        assert!(l.vine_faces_contested > 0, "{label}: fixture: no face contested");
        assert!(reference.cover.faces().len() >= 2 * 512, "{label}: fixture: the faces fell under two chunks");
        for (mode, threads) in [(Mode::Real, 8), (Mode::Real, 2), (Mode::Real, 1), (Mode::Floor1, 8)] {
            let (_, got, _) = drive(big_world(), planned, threads, mode, ticks, Events::default());
            same(&format!("big world {label}, {mode:?} at {threads} threads"), &want, &got, 0);
        }
    }
}

/// **One vine owning nearly every face, and a vine dug out between slices**
/// ([`dominant_world`]): the faces' runs are one vine and some empty; the poor vines starve,
/// and Q loses its root to a dig in the middle of a clock and dies whole on its slice's step.
/// Whole and in four slices, chained and overlapped, against the serial reference.
#[test]
fn one_vine_owning_nearly_every_face_and_a_vine_dug_out_mid_clock() {
    let ev = Events { dig: Some((11, (10, 2, 5))), ..Events::default() };
    for slices in [1, 4] {
        for planned in [false, true] {
            let label = format!("{slices} slices, {}", if planned { "overlapped" } else { "chained" });
            let (reference, want, _) = drive(dominant_world(slices), planned, 1, Mode::Serial, 32, ev);
            assert!(reference.ledger.vine_deaths >= 1, "{label}: fixture: no vine died");
            assert!(!roots(&reference).contains(&at(10, 2, 5)), "{label}: fixture: the dug vine stands");
            for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8)] {
                let (_, got, _) = drive(dominant_world(slices), planned, threads, mode, 32, ev);
                same(&format!("dominant {label}, {mode:?} at {threads} threads"), &want, &got, 0);
            }
        }
    }
}

/// **Slices 40 and 4, with a save and load between slices, a root dug out and a clone
/// stepped beside its original** ([`slices_world`], `E = 40`): the threaded runs, and the
/// clone from the tick it was taken, equal to the serial loops' run with the same reload and
/// dig, after every tick, chained and overlapped.
#[test]
fn sliced_stepping_with_a_reload_a_dig_and_a_clone_is_the_serial_loops_stepping() {
    let ev = Events { reload: Some(70), dig: Some((95, (4, 2, 9))), clone: Some(120) };
    let ticks = 160;
    for slices in [40, 4] {
        for planned in [false, true] {
            let label = format!("{slices} slices, {}", if planned { "overlapped" } else { "chained" });
            let (reference, want, _) = drive(slices_world(slices), planned, 1, Mode::Serial, ticks, Events { clone: None, ..ev });
            let l = &reference.ledger;
            assert!(l.establishments > 0, "{label}: fixture: no birth");
            assert!(l.vine_deaths > 0, "{label}: fixture: no vine died");
            assert!(l.vine_faces_spread > 0, "{label}: fixture: no vine spread");
            assert!(l.crops_set[0] + l.crops_set[1] > 0, "{label}: fixture: no flower set fruit");
            let arms: &[(Mode, usize)] = if slices == 40 { &[(Mode::Floor1, 8), (Mode::Floor1, 2), (Mode::Floor1, 1)] } else { &[(Mode::Floor1, 8), (Mode::Floor1, 2)] };
            for &(mode, threads) in arms {
                let (_, got, twin) = drive(slices_world(slices), planned, threads, mode, ticks, ev);
                let arm = format!("slices {label}, {mode:?} at {threads} threads");
                same(&arm, &want, &got, 0);
                same(&format!("{arm}, the clone"), &want, &twin, 120);
            }
        }
    }
}
