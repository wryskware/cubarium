//! **The ground-cover field core** (GROUNDCOVER-1, `design/groundcover-field-plan-2026-10-18.md`
//! §3, §7 slice 1, §9): the independent test pass, written from the plan and the module's
//! stated contract, not from its output.
//!
//! Every knob a test leans on is set in that test's own config (`field_config` and the
//! per-test lines after it); no default is read back as an expected value. Expected values
//! are hand arithmetic on those settings (`exp(−rate · t)`, sums of four quarters, the
//! founder stand's own fill) or invariants (conservation, cover accounting).
//!
//! Two shapes of fixture:
//! - **Core**: a hand-built [`GroundCover`] driven through `groundcover::{grow, drown}`
//!   with explicit light, root reads and climate, so the soil supply is whatever the test
//!   says it is (the refinement test holds it equal this way, bypassing root footprints).
//! - **World**: a one-slab strip (`voxel_m` 1 m, bedrock floor, soil or rock at
//!   `y = 1..=2`) stepped through [`Flora::step`] for at most a few hundred ticks; the
//!   world itself is never stepped, so water only moves by the plants' withdrawal.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};

use crate::groundcover::{self, CoverStock, FieldCell, FieldRead, GroundCover};
use crate::step::Climate;
use crate::{Command, DeathCause, Flora, FloraConfig, FloraLedger, Ground, SeedCohort, Site, Species};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const CUSHION: Species = Species::Stonecushion;
const COVERS: [Species; 3] = [TURF, PAD, CUSHION];

// ------------------------------------------------------------------ fixtures

/// The field on, every field knob set here (not today's defaults), and the covers' own
/// clocks that a test does not ask for switched off: no curing unless a test sets it, no
/// propagules.
fn field_config() -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: true,
        groundcover_cover_min: 0.05,
        groundcover_drown_per_s: 0.5,
        groundcover_root_side_weight: 0.5,
        groundcover_founder_cover: 1.0,
        ..FloraConfig::default()
    };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
    }
    c
}

fn climate(dt: f64) -> Climate {
    Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 0, dt }
}

fn read(available: f64, moisture: f64, saturated: f64) -> FieldRead {
    FieldRead { moisture, available, saturated }
}

/// A stock of `species` holding `cover` of a `faces`-face cell, its base at `fill` of the
/// occupied area's `wood_max`, half its foliage and reserve capacities, mineral at
/// `n_tissue`: room to grow in every pool.
fn stock(c: &FloraConfig, species: Species, cover: f64, faces: u32, fill: f64) -> CoverStock {
    let sc = c.species(species);
    let area = cover * f64::from(faces);
    let wood = fill * sc.wood_max * area;
    let foliage = 0.5 * sc.alpha * wood;
    let reserve = 0.5 * sc.reserve_cap * wood;
    CoverStock {
        species,
        cover,
        wood,
        foliage,
        reserve,
        mineral: sc.n_tissue * (wood + foliage + reserve),
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        parcel: 0.0,
    }
}

/// `stock` scaled by `k` in every extensive pool (cover is a fraction: unchanged).
fn scaled(s: CoverStock, k: f64) -> CoverStock {
    CoverStock {
        wood: s.wood * k,
        foliage: s.foliage * k,
        reserve: s.reserve * k,
        mineral: s.mineral * k,
        ..s
    }
}

fn field_of(cells: Vec<FieldCell>) -> GroundCover {
    let mut f = GroundCover::default();
    f.cells = cells;
    f.reindex();
    f
}

/// Organic, mineral and energy on the ground (every dead pool and the site pool's
/// mineral), summed over `ground`.
fn ground_totals(ground: &[Ground]) -> (f64, f64, f64) {
    ground.iter().fold((0.0, 0.0, 0.0), |(o, m, e), g| {
        (
            o + g.litter + g.dead_wood,
            m + g.mineral + g.litter_mineral + g.dead_wood_mineral,
            e + g.litter_energy + g.dead_wood_energy,
        )
    })
}

/// The core's own closed books: field + ground + what the ledger says left or came in.
/// Organic: field + dead pools + respired − fixed; mineral: field + ground; energy: field
/// + dead pools + heat − light.
fn core_books(c: &FloraConfig, f: &GroundCover, ground: &[Ground], l: &FloraLedger) -> (f64, f64, f64) {
    let (fo, fm, fe) = f.stocks(c);
    let (go, gm, ge) = ground_totals(ground);
    (fo + go + l.respired_out - l.fixed_in, fm + gm, fe + ge + l.heat_out - l.light_in)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-9)
}

/// **Cover accounting**: in this slice cover only shrinks, so what was founded less what
/// was lost under every cause is what stands now, in faces.
fn assert_cover_accounts(f: &GroundCover, l: &FloraLedger, when: &str) {
    for s in COVERS {
        let founded = l.cover_founded[s.index()];
        let lost: f64 = (0..DeathCause::COUNT).map(|c| l.cover_lost[c][s.index()]).sum();
        let standing = f.totals(s).faces;
        assert!(
            (founded - lost - standing).abs() <= 1e-9 * founded.max(1.0),
            "{when}: {s:?} founded {founded} − lost {lost} ≠ standing {standing} faces"
        );
    }
}

/// A one-slab strip, `voxel_m` 1 m, height 8, day clock off, bedrock floor at `y = 0`.
fn empty_strip(width: u32) -> World {
    World::empty(VoxelConfig {
        width,
        height: 8,
        depth: 1,
        voxel_m: 1.0,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    })
}

/// Turn the air voxel `(x, y, 0)` into `material` holding `pore` of its capacity.
fn fill(w: &mut World, x: i64, y: u32, material: Material, pore: f64) {
    let want = pore * Materials::DEFAULT.pore_capacity(material) * w.config().voxel_volume();
    if want > 0.0 {
        let got = w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: want });
        assert!((got - want).abs() < 1e-12, "fixture: the void took {got} of {want}");
    }
    w.apply(WorldCommand::SetMaterial { x, y, z: 0, material });
}

fn soil_pore_at(a: f64) -> f64 {
    let wp = Materials::DEFAULT.wilting_point(Material::Soil);
    wp + a * (Materials::DEFAULT.field_capacity(Material::Soil) - wp)
}

#[derive(Clone, Copy)]
enum Col {
    /// Soil at `y = 1..=2` at available water `a`.
    Soil(f64),
    /// Rock at `y = 1..=2`.
    Rock,
    /// Soil at available water `a`, with `m` metres of free water standing over it.
    Flooded(f64, f64),
    /// No solid at all: no support face.
    Void,
}

fn strip(cols: &[Col]) -> World {
    let mut w = empty_strip(cols.len() as u32);
    for (x, col) in cols.iter().enumerate() {
        let x = x as i64;
        match *col {
            Col::Soil(a) => {
                for y in 1..=2 {
                    fill(&mut w, x, y, Material::Soil, soil_pore_at(a));
                }
            }
            Col::Rock => {
                for y in 1..=2 {
                    w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Rock });
                }
            }
            Col::Flooded(a, m) => {
                for y in 1..=2 {
                    fill(&mut w, x, y, Material::Soil, soil_pore_at(a));
                }
                let cell = w.config().voxel_volume();
                let mut left = m;
                let mut y = 3;
                while left > 1e-12 {
                    let v = left.min(1.0) * cell;
                    w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: v });
                    left -= left.min(1.0);
                    y += 1;
                }
                let d = w.view().water_depth_m(x, 2, 0);
                assert!((d - m).abs() < 1e-9, "fixture: column {x} stands {d} m, want {m}");
            }
            Col::Void => {
                w.apply(WorldCommand::SetMaterial { x, y: 0, z: 0, material: Material::Air });
            }
        }
    }
    w
}

fn face(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

fn seed(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) -> bool {
    flora.apply(world, Command::SeedOnFace { site, species, wood })
}

fn assert_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!(
            (held - expected).abs() <= 1e-9 * held.abs().max(1e-6),
            "{when}: flora {what} holds {held}, the ledger expects {expected}"
        );
    }
}

// ------------------------------------------------------------------ founding

/// **Founding cover in faces equals the founder stands it replaces** (plan §7 slice 1's
/// t = 0 check, §3.8): the same `SeedOnFace` commands for the three covers, switch off and
/// on, are accepted and refused alike; the field's cover in faces per species equals the
/// stands of that species the off run founded; and each founder books the very seeded
/// organic, mineral and energy (and site pool) the founder stand books — its stocks are a
/// founder stand's fill per occupied face. With the switch on no cover stand exists.
#[test]
fn field_founders_match_the_founder_stands_they_replace() {
    let cols = [Col::Soil(0.8), Col::Soil(0.8), Col::Soil(0.8), Col::Rock, Col::Soil(0.8), Col::Rock];
    let world = strip(&cols);
    let on_cfg = field_config();
    let off_cfg = FloraConfig { groundcover_field: false, ..on_cfg.clone() };
    let mut on = Flora::new(on_cfg.clone());
    let mut off = Flora::new(off_cfg);
    let below = |s: Species| 0.5 * on_cfg.species(s).alive_min;
    let full = |s: Species| on_cfg.species(s).wood_max;
    // (site, species, wood): full founders, a smaller one, one below alive_min (refused),
    // a second founder of the same species on a taken face (refused), and another cover on
    // a face a full-cover founder holds (refused: a face holds one plant / no free cover).
    let commands = [
        (face(0), TURF, full(TURF)),
        (face(1), TURF, 0.6 * full(TURF)),
        (face(2), PAD, full(PAD)),
        (face(3), CUSHION, full(CUSHION)),
        (face(4), PAD, below(PAD)),
        (face(0), TURF, full(TURF)),
        (face(2), TURF, full(TURF)),
        (face(5), CUSHION, 0.7 * full(CUSHION)),
    ];
    for (site, species, wood) in commands {
        let a = seed(&mut off, &world, site, species, wood);
        let b = seed(&mut on, &world, site, species, wood);
        assert_eq!(a, b, "{species:?} on {site:?} at wood {wood}: stand path {a}, field path {b}");
    }
    assert!(on.stands.is_empty(), "with the field on no cover is a stand");
    for s in COVERS {
        let stands = off.stands.iter().filter(|st| st.species == s).count();
        assert!(stands > 0, "fixture: some {s:?} founded");
        let t = on.field.totals(s);
        assert!(
            (t.faces - stands as f64).abs() < 1e-12,
            "{s:?}: {} faces of cover against {stands} founder stands",
            t.faces
        );
        assert!((on.ledger.cover_founded[s.index()] - stands as f64).abs() < 1e-12);
        let wood: f64 = off.stands.iter().filter(|st| st.species == s).map(|st| st.wood).sum();
        let foliage: f64 = off.stands.iter().filter(|st| st.species == s).map(|st| st.foliage).sum();
        let reserve: f64 = off.stands.iter().filter(|st| st.species == s).map(|st| st.reserve).sum();
        assert!(close(t.wood, wood, 1e-12), "{s:?} base {} vs stand wood {wood}", t.wood);
        assert!(close(t.foliage, foliage, 1e-12), "{s:?} foliage {} vs {foliage}", t.foliage);
        assert!(close(t.reserve, reserve, 1e-12), "{s:?} reserve {} vs {reserve}", t.reserve);
    }
    let (lo, ln) = (&off.ledger, &on.ledger);
    assert!(close(ln.seeded_organic_in, lo.seeded_organic_in, 1e-12));
    assert!(close(ln.seeded_mineral_in, lo.seeded_mineral_in, 1e-12), "site pools and tissue mineral");
    assert!(close(ln.seeded_energy_in, lo.seeded_energy_in, 1e-12));
    assert_eq!(on.ground, off.ground, "the same sites provisioned with the same pools");
    assert_closes(&on, "after founding");

    // Half a face per founder: half the stocks, half the faces.
    let mut half = Flora::new(FloraConfig { groundcover_founder_cover: 0.5, ..on_cfg.clone() });
    assert!(seed(&mut half, &world, face(0), TURF, full(TURF)));
    let t = half.field.totals(TURF);
    let sc = on_cfg.species(TURF);
    assert!((t.faces - 0.5).abs() < 1e-12);
    assert!(close(t.wood, 0.5 * sc.wood_max, 1e-12), "base fills the occupied half-face: {}", t.wood);
    assert!(close(t.foliage, 0.5 * sc.alpha * sc.wood_max, 1e-12));
    // The same species again is refused though half the face is free (one stock per
    // species per cell); a second species fits beside it in the free half, a third does not.
    assert!(!seed(&mut half, &world, face(0), TURF, full(TURF)), "one stock per species per cell");
    assert!(seed(&mut half, &world, face(0), PAD, full(PAD)));
    assert!(!seed(&mut half, &world, face(0), CUSHION, full(CUSHION)), "no free cover left");
    assert_closes(&half, "after half-face founding");
}

/// **`SeedBeneath` refuses a cover with the field on** (it never becomes a stand), while
/// the same command with the switch off plants it under the crown.
#[test]
fn seed_beneath_refuses_a_cover_species_only_with_the_field_on() {
    let world = strip(&[Col::Soil(0.8), Col::Soil(0.8), Col::Soil(0.8)]);
    for on in [false, true] {
        let mut flora = Flora::new(FloraConfig { groundcover_field: on, ..field_config() });
        let crown = flora.config().species(Species::Bloomcrown).wood_max;
        assert!(seed(&mut flora, &world, face(1), Species::Bloomcrown, crown), "fixture: a crown");
        let wood = flora.config().species(TURF).wood_max;
        let took = flora.apply(&world, Command::SeedBeneath { site: face(1), species: TURF, wood });
        assert_eq!(took, !on, "SeedBeneath springturf with the field {on}");
        assert!(flora.field.is_empty());
    }
}

// ------------------------------------------------------------------ the switch

/// **Switch off: the field stays empty and its knobs are inert.** The default config and
/// one with every field knob moved far off, both with the switch off, found the three covers
/// and a crown and step alike to the bit: same stands, ground and ledger, no field.
#[test]
fn with_the_switch_off_the_field_is_empty_and_its_knobs_change_nothing() {
    let cols = [Col::Soil(0.8), Col::Soil(0.3), Col::Rock, Col::Soil(0.8), Col::Flooded(0.8, 1.5)];
    let base = FloraConfig { groundcover_field: false, ..FloraConfig::default() };
    let wild = FloraConfig {
        groundcover_cover_min: 0.9,
        groundcover_drown_per_s: 50.0,
        groundcover_root_side_weight: 0.0,
        groundcover_founder_cover: 0.1,
        ..base.clone()
    };
    let mut runs = Vec::new();
    for c in [base, wild] {
        let mut world = strip(&cols);
        let mut flora = Flora::new(c);
        for (x, s) in [(0, TURF), (1, PAD), (2, CUSHION), (3, Species::Bloomcrown), (4, TURF)] {
            let wood = flora.config().species(s).wood_max;
            assert!(seed(&mut flora, &world, face(x), s, wood), "fixture: {s:?} founded");
        }
        for _ in 0..120 {
            flora.step(&mut world);
            assert!(flora.field.is_empty(), "the switch is off: no field");
        }
        runs.push(flora);
    }
    let (a, b) = (&runs[0], &runs[1]);
    assert!(a.stands.iter().any(|s| s.species == TURF), "fixture: the turf stands live as stands");
    assert_eq!(a.stands, b.stands, "stands differ with only field knobs moved");
    assert_eq!(a.ground, b.ground);
    assert_eq!(a.ledger, b.ledger);
}

/// **A cover's seeds never germinate as stands with the field on.** A rich bank of each
/// cover's seeds on a wet, open soil face: with the switch off the bank comes up as a stand
/// of that species (the fixture's control: the gates pass); with it on, no stand of the
/// species ever appears.
#[test]
fn cover_seeds_never_come_up_as_stands_with_the_field_on() {
    for species in [TURF, PAD] {
        let mut seen = [false; 2];
        for (i, on) in [false, true].into_iter().enumerate() {
            let mut world = strip(&[Col::Soil(1.0), Col::Soil(1.0), Col::Soil(1.0)]);
            let mut c = FloraConfig { groundcover_field: on, ..field_config() };
            c.sprout_after_arming = false;
            let c = c.drop_seeds_checked_each_tick();
            let mut flora = Flora::new(c);
            // A site pool first (a founder of another species books it), then the bank.
            let sc = flora.config().species(species).clone();
            let site = face(1);
            flora.ground.push(Ground::new(site, 5.0));
            flora.ledger.seeded_mineral_in += 5.0;
            let organic = 20.0 * sc.alive_min;
            flora.ground[0].seeds.push(SeedCohort { species, organic, mineral: sc.n_tissue * organic, bin_start_tick: 0 });
            flora.ledger.seeded_organic_in += organic;
            flora.ledger.seeded_mineral_in += sc.n_tissue * organic;
            flora.ledger.seeded_energy_in += sc.energy_density * organic;
            for _ in 0..200 {
                flora.step(&mut world);
                if flora.stands.iter().any(|s| s.species == species) {
                    seen[i] = true;
                }
            }
            assert_closes(&flora, &format!("{species:?} field {on}"));
        }
        assert!(seen[0], "control: with the switch off the {species:?} bank comes up as a stand");
        assert!(!seen[1], "with the field on a {species:?} seed never became a stand");
    }
}

// ------------------------------------------------------------------ conservation (world)

/// **Conservation through every path the slice has**: founding, growth, drinking, cure,
/// dormancy death, drowning to extinction, `Clear` and a pruned face, on a world strip
/// stepped tick by tick. After every tick: the flora's organic, mineral and energy equal
/// the ledger's expectation; the soil's water lost equals what the plant layer booked as
/// transpired, and on ticks no stock died that equals the water credited to the field's
/// stocks. (Cover accounting is the core tests' subject: `Clear` and pruning remove cover
/// without a death cause.)
#[test]
fn the_field_conserves_through_growth_cure_drowning_clear_prune_and_extinction() {
    let mut c = field_config();
    // Fast clocks so a 300-tick (15 s) run passes through every path.
    c.groundcover_drown_per_s = 2.0;
    {
        let t = c.species_mut(TURF);
        t.cure_water = 0.3;
        t.cure_resume_water = 0.6;
        t.cure_after_s = 0.5;
        t.cure_max_s = 2.0;
        // Own column only, so the dry turf reads its dry soil and not its wet neighbours.
        t.rooting_radius = 0;
    }
    c.species_mut(CUSHION).drown_depth_m = 0.5;
    // x0 turf wet, x1 pad wet (cleared), x2 turf dry (cures, dies past cure_max_s),
    // x3 cushion under 1.5 m of water (drowns), x4 cushion on rock (pruned), x5 turf wet.
    let cols = [
        Col::Soil(0.9),
        Col::Soil(0.9),
        Col::Soil(0.0),
        Col::Flooded(0.9, 1.5),
        Col::Rock,
        Col::Soil(0.9),
    ];
    let mut world = strip(&cols);
    let mut flora = Flora::new(c.clone());
    for (x, s) in [(0, TURF), (1, PAD), (2, TURF), (3, CUSHION), (4, CUSHION), (5, TURF)] {
        let wood = c.species(s).wood_max;
        assert!(seed(&mut flora, &world, face(x), s, wood), "fixture: {s:?} on x{x}");
    }
    assert!(flora.stands.is_empty());
    assert_closes(&flora, "founded");
    let water0 = world.view().stored_m3();
    let mut credited_checks = 0;
    for tick in 0..300 {
        if tick == 50 {
            assert!(flora.apply(&world, Command::Clear { x: 1, z: 0 }), "Clear takes the field cell");
            assert!(flora.field.cell_at(face(1)).is_none());
        }
        if tick == 80 {
            world.apply(WorldCommand::SetMaterial { x: 4, y: 2, z: 0, material: Material::Air });
        }
        let t0 = flora.ledger.transpired_m3;
        let extinct0: u64 = flora.ledger.cover_extinct.iter().sum();
        flora.step(&mut world);
        let when = format!("tick {tick}");
        assert_closes(&flora, &when);
        let water = world.view().stored_m3();
        assert!(
            (water + flora.ledger.transpired_m3 - water0).abs() <= 1e-12 * water0,
            "{when}: soil water {water} + transpired {} ≠ {water0}",
            flora.ledger.transpired_m3
        );
        let extinct: u64 = flora.ledger.cover_extinct.iter().sum();
        if extinct == extinct0 {
            let drank = flora.ledger.transpired_m3 - t0;
            let credited: f64 = flora.field.cells.iter().flat_map(|c| &c.stocks).map(|s| s.water_m3).sum();
            assert!(
                (drank - credited).abs() <= 1e-12 * drank.abs().max(1e-12),
                "{when}: the soil gave {drank} m³, the field's stocks were credited {credited}"
            );
            if drank > 0.0 {
                credited_checks += 1;
            }
        }
    }
    // Every path was taken.
    let l = &flora.ledger;
    assert!(credited_checks > 0, "the field drank");
    assert!(l.cures[TURF.index()] > 0, "the dry turf cured");
    assert!(flora.field.cell_at(face(2)).is_none(), "the dormant turf died past cure_max_s");
    assert!(flora.field.cell_at(face(3)).is_none(), "the drowned cushion is gone");
    assert!(l.cover_lost[DeathCause::Drowned.index()][CUSHION.index()] > 0.0);
    assert!(flora.field.cell_at(face(4)).is_none(), "the pruned face's cell is gone");
    assert!(l.removed_organic_out > 0.0, "Clear and prune booked out");
    assert!(flora.field.cell_at(face(0)).is_some() && flora.field.cell_at(face(5)).is_some(), "wet turf lives");
    assert!(l.fixed_in > 0.0, "the living turf fixed carbon");
}

// ------------------------------------------------------------------ dormancy

/// The springturf with an explicit curing band: dry below 0.3, awake at 0.6, curing after
/// three 2-s steps, shedding half its foliage.
fn cure_config(cure_max_s: f64) -> FloraConfig {
    let mut c = field_config();
    let t = c.species_mut(TURF);
    t.cure_water = 0.3;
    t.cure_resume_water = 0.6;
    t.cure_after_s = 6.0;
    t.cure_max_s = cure_max_s;
    t.cure_shed = 0.5;
    c
}

/// **A cured cell wakes when water returns, and not before.** Three dry steps cure it
/// (half its foliage to litter, one cure booked); water between the cure and resume points
/// keeps it dormant; water at the resume point wakes it (one wake booked), and with light
/// and water it regrows its foliage. The core's books close at every step.
#[test]
fn a_cured_cell_wakes_when_water_returns() {
    let c = cure_config(0.0);
    let dt = 2.0;
    let site = face(0);
    let mut field = field_of(vec![FieldCell { site, faces: 1, stocks: vec![stock(&c, TURF, 0.8, 1, 0.9)] }]);
    let mut ground = vec![Ground::new(site, 5.0)];
    let mut l = FloraLedger::default();
    let books0 = core_books(&c, &field, &ground, &l);
    let dry = read(0.1, 0.0, 0.0);
    let between = read(0.45, 0.5, 0.0);
    let wet = read(0.8, 1.0, 0.0);
    let s = |f: &GroundCover| *f.cells[0].stock(TURF).expect("alive");
    let step = |f: &mut GroundCover, g: &mut Vec<Ground>, l: &mut FloraLedger, r: FieldRead| {
        groundcover::grow(&c, f, g, l, &[0.9], &[r], climate(dt), &crate::spread::Active::all());
        let b = core_books(&c, f, g, l);
        for (x, y) in [(b.0, books0.0), (b.1, books0.1), (b.2, books0.2)] {
            assert!(close(x, y, 1e-12), "core books {x} vs {y}");
        }
    };
    let f_before = s(&field).foliage;
    step(&mut field, &mut ground, &mut l, dry);
    step(&mut field, &mut ground, &mut l, dry);
    assert!(!s(&field).cured, "not cured before cure_after_s");
    let f_pre = s(&field).foliage;
    step(&mut field, &mut ground, &mut l, dry);
    assert!(s(&field).cured, "cured at cure_after_s dry");
    assert_eq!(l.cures[TURF.index()], 1);
    assert!(s(&field).foliage <= 0.5 * f_pre + 1e-12, "shed cure_shed of its foliage");
    let cured_foliage = s(&field).foliage;
    for _ in 0..5 {
        step(&mut field, &mut ground, &mut l, between);
        assert!(s(&field).cured, "below cure_resume_water it stays dormant");
    }
    assert_eq!(l.cure_wakes[TURF.index()], 0);
    step(&mut field, &mut ground, &mut l, wet);
    assert!(!s(&field).cured, "woke at cure_resume_water");
    assert_eq!(l.cure_wakes[TURF.index()], 1);
    for _ in 0..30 {
        step(&mut field, &mut ground, &mut l, wet);
    }
    assert!(!s(&field).cured);
    assert!(
        s(&field).foliage > cured_foliage && s(&field).foliage > 0.5 * f_before,
        "regrew its foliage: {} from {cured_foliage}",
        s(&field).foliage
    );
}

/// **A cell dormant past `cure_max_s` dies whole**: still there two steps into its
/// dormancy, gone once dormant past `cure_max_s` (8 s = four steps; one step of slack), its
/// whole stock on the ground (nothing left in the field), one extinction booked, and its
/// whole cover booked lost under drought.
#[test]
fn a_cell_dormant_past_cure_max_dies_whole_and_books_its_cover_lost_to_drought() {
    let c = cure_config(8.0);
    let dt = 2.0;
    let site = face(0);
    let s0 = stock(&c, TURF, 0.8, 1, 0.9);
    let mut field = field_of(vec![FieldCell { site, faces: 1, stocks: vec![s0] }]);
    let mut ground = vec![Ground::new(site, 5.0)];
    let mut l = FloraLedger::default();
    l.cover_founded[TURF.index()] = s0.cover;
    let books0 = core_books(&c, &field, &ground, &l);
    let dry = read(0.1, 0.0, 0.0);
    let mut cured_at = None;
    let mut gone_at = None;
    for k in 1..=12 {
        groundcover::grow(&c, &mut field, &mut ground, &mut l, &[0.9], &[dry], climate(dt), &crate::spread::Active::all());
        match field.cells.first().and_then(|c| c.stock(TURF)) {
            Some(s) if s.cured && cured_at.is_none() => cured_at = Some(k),
            Some(_) => {}
            None => {
                gone_at = Some(k);
                break;
            }
        }
    }
    let cured_at = cured_at.expect("it cured");
    let gone_at = gone_at.expect("a dormancy past cure_max_s kills it");
    assert!(gone_at >= cured_at + 3, "alive while dormant short of cure_max_s: cured {cured_at}, gone {gone_at}");
    assert!(gone_at <= cured_at + 5, "dead once dormant past cure_max_s: cured {cured_at}, gone {gone_at}");
    assert!(field.is_empty(), "no stock left behind");
    assert_eq!(l.cover_extinct[TURF.index()], 1);
    let b = core_books(&c, &field, &ground, &l);
    assert!(close(b.0, books0.0, 1e-12) && close(b.1, books0.1, 1e-12) && close(b.2, books0.2, 1e-12));
    assert!(ground[0].dead_wood > 0.0 && ground[0].litter > 0.0, "base to dead wood, the rest to litter");
    let drought = l.cover_lost[DeathCause::Drought.index()][TURF.index()];
    assert_cover_accounts(&field, &l, "after the drought death");
    assert!(
        (drought - s0.cover).abs() < 1e-9,
        "the whole founded cover {} is lost to drought, booked {drought}",
        s0.cover
    );
}

// ------------------------------------------------------------------ extinction

/// **Extinction with no immigration leaves nothing behind.** A patch in the dark (no
/// income) pays upkeep from its reserve, then dies back: its cover never stands on more area
/// than its base holds alive (`W / (faces · alive_min)`), the cover accounts close every
/// step, and once below `groundcover_cover_min` it dies whole — the field empty, its organic
/// on the ground as dead wood and litter (less what it respired), its mineral back on the
/// ground, one extinction. Nothing comes back afterwards.
#[test]
fn a_starving_patch_retreats_then_dies_whole_returning_its_stock_to_the_ground() {
    let mut c = field_config();
    {
        let t = c.species_mut(PAD);
        t.maintenance = 1e-3;
        t.dieback = 1.0;
    }
    let dt = 100.0;
    let site = face(0);
    let s0 = stock(&c, PAD, 1.0, 1, 1.0);
    let mut field = field_of(vec![FieldCell { site, faces: 1, stocks: vec![s0] }]);
    let mut ground = vec![Ground::new(site, 2.0)];
    let mut l = FloraLedger::default();
    l.cover_founded[PAD.index()] = s0.cover;
    let books0 = core_books(&c, &field, &ground, &l);
    let alive_min = c.species(PAD).alive_min;
    let mut steps = 0;
    let mut retreated = false;
    while !field.is_empty() {
        steps += 1;
        assert!(steps <= 2000, "a patch with no income never died");
        groundcover::grow(&c, &mut field, &mut ground, &mut l, &[0.0], &[read(0.8, 1.0, 0.0)], climate(dt), &crate::spread::Active::all());
        assert_cover_accounts(&field, &l, &format!("step {steps}"));
        if let Some(s) = field.cells.first().and_then(|c| c.stock(PAD)) {
            assert!(
                s.cover <= s.wood / alive_min + 1e-12,
                "step {steps}: cover {} stands on more than its base {} holds",
                s.cover,
                s.wood
            );
            retreated |= s.cover < s0.cover;
        }
    }
    assert!(retreated, "the cover retreated before the remnant died");
    assert_eq!(l.cover_extinct[PAD.index()], 1);
    assert_eq!(l.fixed_in, 0.0, "fixture: no light, no income");
    let b = core_books(&c, &field, &ground, &l);
    assert!(close(b.0, books0.0, 1e-12), "organic {} vs {}", b.0, books0.0);
    assert!(close(b.1, books0.1, 1e-12), "mineral {} vs {}", b.1, books0.1);
    assert!(close(b.2, books0.2, 1e-12), "energy {} vs {}", b.2, books0.2);
    assert!(ground[0].dead_wood + ground[0].litter > 0.0);
    // No immigration: further steps change nothing.
    let g = ground.clone();
    for _ in 0..5 {
        groundcover::grow(&c, &mut field, &mut ground, &mut l, &[], &[], climate(dt), &crate::spread::Active::all());
    }
    assert!(field.is_empty());
    assert_eq!(ground, g);
}

// ------------------------------------------------------------------ drowning

/// **Drowning is a rate.** Cells of turf under no water, under water shallower than its
/// `drown_depth_m`, and under water deeper than it: only the deep ones lose cover, by
/// `1 − exp(−rate · dt)` each call, so cover falls as `exp(−rate · t)` with submerged time
/// whatever the step (two 1-s calls equal one 2-s call); the per-face stocks are unchanged
/// (stocks go with the cover); what is lost goes to the cell's ground with its mineral and
/// energy; and the drowned cover is booked under its cause.
#[test]
fn drowning_takes_cover_at_a_rate_and_none_when_dry() {
    let mut c = field_config();
    c.groundcover_drown_per_s = 0.1;
    c.groundcover_cover_min = 1e-6;
    c.species_mut(TURF).drown_depth_m = 0.5;
    // x0 dry, x1 0.3 m (shallower than drown_depth_m), x2 and x3 1.5 m.
    let world = strip(&[Col::Soil(0.5), Col::Flooded(0.5, 0.3), Col::Flooded(0.5, 1.5), Col::Flooded(0.5, 1.5)]);
    let view = world.view();
    let s0 = stock(&c, TURF, 0.9, 1, 0.8);
    let mut fields: Vec<GroundCover> = Vec::new();
    for _ in 0..2 {
        fields.push(field_of((0..4).map(|x| FieldCell { site: face(x), faces: 1, stocks: vec![s0] }).collect()));
    }
    let mut grounds = vec![(0..4).map(|x| Ground::new(face(x), 1.0)).collect::<Vec<_>>(); 2];
    let mut ls = vec![FloraLedger::default(); 2];
    let books0 = core_books(&c, &fields[0], &grounds[0], &ls[0]);
    // Arm 0: ten 1-s calls. Arm 1: five 2-s calls.
    let mut covers = Vec::new();
    for k in 1..=10 {
        groundcover::drown(&c, &mut fields[0], &mut grounds[0], &mut ls[0], &view, 1.0, &crate::spread::Active::all());
        if k % 2 == 0 {
            groundcover::drown(&c, &mut fields[1], &mut grounds[1], &mut ls[1], &view, 2.0, &crate::spread::Active::all());
        }
        covers.push(fields[0].cover_at(face(2), TURF));
    }
    for w in covers.windows(2) {
        assert!(w[1] < w[0], "more submerged time, more loss: {covers:?}");
    }
    for (arm, f) in fields.iter().enumerate() {
        assert_eq!(f.cell_at(face(0)).unwrap().stocks[0], s0, "arm {arm}: dry cell untouched");
        assert_eq!(f.cell_at(face(1)).unwrap().stocks[0], s0, "arm {arm}: shallow cell untouched");
        for x in [2, 3] {
            let s = f.cell_at(face(x)).unwrap().stocks[0];
            let want = s0.cover * (-0.1f64 * 10.0).exp();
            assert!(close(s.cover, want, 1e-12), "arm {arm}: cover {} after 10 s submerged, want {want}", s.cover);
            assert!(close(s.wood / s.cover, s0.wood / s0.cover, 1e-12), "per-face base unchanged");
            assert!(close(s.foliage / s.cover, s0.foliage / s0.cover, 1e-12), "per-face foliage unchanged");
            assert!(close(s.mineral / s.cover, s0.mineral / s0.cover, 1e-12), "per-face mineral unchanged");
        }
        let b = core_books(&c, f, &grounds[arm], &ls[arm]);
        assert!(close(b.0, books0.0, 1e-12) && close(b.1, books0.1, 1e-12) && close(b.2, books0.2, 1e-12));
        let lost = ls[arm].cover_lost[DeathCause::Drowned.index()][TURF.index()];
        let want = 2.0 * s0.cover * (1.0 - (-1.0f64).exp());
        assert!(close(lost, want, 1e-12), "arm {arm}: drowned cover booked {lost}, want {want}");
        for x in [0, 1] {
            let g = grounds[arm].iter().find(|g| g.site == face(x)).unwrap();
            assert_eq!(g.litter + g.dead_wood, 0.0, "arm {arm}: nothing dropped on x{x}");
        }
    }
    // With the knob at zero nothing drowns at all.
    let mut off = field_of(vec![FieldCell { site: face(2), faces: 1, stocks: vec![s0] }]);
    let mut g = vec![Ground::new(face(2), 1.0)];
    let mut l = FloraLedger::default();
    groundcover::drown(&FloraConfig { groundcover_drown_per_s: 0.0, ..c.clone() }, &mut off, &mut g, &mut l, &view, 10.0, &crate::spread::Active::all());
    assert_eq!(off.cells[0].stocks[0], s0);
}

// ------------------------------------------------------------------ refinement

/// **Refinement** (Astra §9, the module's units contract): the same patch as one 4-face
/// cell holding totals `S` on a pool `4N`, or as four 1-face cells holding `S / 4` on `N`
/// each, gives the same foliage, base, reserve, mineral, cover area, income, respiration and
/// ground flows, step after step, through growth, aeration stress, a night, a cure and a
/// wake. The soil supply is held equal by handing every stock the same root read (the cells'
/// root footprints are bypassed: `grow` takes the reads as given).
#[test]
fn one_four_face_cell_grows_exactly_as_four_one_face_cells() {
    let mut c = cure_config(0.0);
    c.species_mut(TURF).cure_after_s = 4.0;
    // Two starts: pools half full on a small base (the reflush and reserve paths run), and
    // foliage and reserve full on a base at 0.9 of its area's cap (income goes on to the
    // base and the base cap, `wood_max` · occupied area, binds).
    refine(&c, stock(&c, TURF, 0.6, 4, 0.4), false);
    let mut s = stock(&c, TURF, 0.6, 4, 0.9);
    let sc = c.species(TURF);
    s.foliage = sc.alpha * s.wood;
    s.reserve = sc.reserve_cap * s.wood;
    s.mineral = sc.n_tissue * s.organic();
    refine(&c, s, true);
}

fn refine(c: &FloraConfig, s: CoverStock, base_grows: bool) {
    let c = c.clone();
    let dt = 2.0;
    let n = 3.0;
    let big = face(0);
    let mut one = field_of(vec![FieldCell { site: big, faces: 4, stocks: vec![s] }]);
    let mut g_one = vec![Ground::new(big, 4.0 * n)];
    let quarters: Vec<Site> = (1..=4).map(face).collect();
    let mut four = field_of(quarters.iter().map(|&q| FieldCell { site: q, faces: 1, stocks: vec![scaled(s, 0.25)] }).collect());
    let mut g_four: Vec<Ground> = quarters.iter().map(|&q| Ground::new(q, n)).collect();
    let (mut l1, mut l4) = (FloraLedger::default(), FloraLedger::default());
    let mut seen_cure = false;
    let mut seen_wake = false;
    let mut max_wood: f64 = 0.0;
    for k in 0..60 {
        let (r, light, mut cl) = match k {
            0..=11 => (read(0.9, 1.0, 0.0), 0.9, climate(dt)),
            12..=17 => (read(0.9, 0.8, 0.6), 0.7, climate(dt)),
            18..=23 => (read(0.9, 1.0, 0.0), 0.0, climate(dt)),
            24..=33 => (read(0.1, 0.0, 0.0), 0.8, climate(dt)),
            _ => (read(0.9, 1.0, 0.0), 0.8, climate(dt)),
        };
        if (18..=23).contains(&k) {
            cl.daylight = 0.0;
            cl.night = 0.5;
            cl.to_dawn_s = Some(600.0 - 2.0 * f64::from(k - 18));
        }
        groundcover::grow(&c, &mut one, &mut g_one, &mut l1, &[light], &[r], cl, &crate::spread::Active::all());
        groundcover::grow(&c, &mut four, &mut g_four, &mut l4, &[light; 4], &[r; 4], cl, &crate::spread::Active::all());
        assert_eq!(one.cells.len(), 1, "fixture: the patch lives");
        let a = one.cells[0].stocks[0];
        let sum = |f: fn(&CoverStock) -> f64| four.cells.iter().map(|c| f(&c.stocks[0])).sum::<f64>();
        let when = format!("step {k}");
        for (what, x, y) in [
            ("foliage", a.foliage, sum(|s| s.foliage)),
            ("base", a.wood, sum(|s| s.wood)),
            ("reserve", a.reserve, sum(|s| s.reserve)),
            ("mineral", a.mineral, sum(|s| s.mineral)),
            ("area", a.cover * 4.0, sum(|s| s.cover)),
        ] {
            assert!(close(x, y, 1e-9), "{when}: {what} one cell {x}, four cells {y}");
        }
        for q in &four.cells {
            assert!(close(q.stocks[0].cover, a.cover, 1e-9), "{when}: cover fraction is intensive");
            assert_eq!(q.stocks[0].cured, a.cured, "{when}: the quarters cure with the whole");
        }
        let (go, gm, ge) = ground_totals(&g_one);
        let (fo, fm, fe) = ground_totals(&g_four);
        for (what, x, y) in [
            ("ground organic", go, fo),
            ("ground mineral", gm, fm),
            ("ground energy", ge, fe),
            ("fixed", l1.fixed_in, l4.fixed_in),
            ("respired", l1.respired_out, l4.respired_out),
            ("heat", l1.heat_out, l4.heat_out),
            ("foliage built", l1.foliage_built[TURF.index()], l4.foliage_built[TURF.index()]),
        ] {
            assert!(close(x, y, 1e-9), "{when}: {what} one cell {x}, four cells {y}");
        }
        seen_cure |= a.cured;
        max_wood = max_wood.max(a.wood);
        seen_wake |= l1.cure_wakes[TURF.index()] > 0;
    }
    assert!(l1.fixed_in > 0.0 && seen_cure && seen_wake, "fixture: growth, a cure and a wake all happened");
    assert!(l1.foliage_built[TURF.index()] > 0.0, "fixture: foliage was built");
    if base_grows {
        assert!(max_wood > s.wood, "fixture: the base grew toward its cap");
    }
}

// ------------------------------------------------------------------ root access

fn access(world: &World, site: Site, depth: u32, radius: u32, side: f64) -> Vec<(u32, f64)> {
    let mut out = Vec::new();
    groundcover::root_access_into(&world.view(), site, depth, radius, side, &mut out);
    out.sort_by_key(|e| e.0);
    out
}

fn idx(world: &World, x: i64, y: u32) -> u32 {
    world.config().index(x, y, 0) as u32
}

/// **Root access on flat soil and at rock/soil edges** (Astra §9; GROUNDCOVER-PARITY: the
/// stand's root box): on flat soil a face reaches every soil cell of each footprint column
/// inside the window, its own column at 1 and the others at the side weight, `x` wrapping at
/// the world's edge; a rock face reaches only the soil column beside it, at the side weight,
/// and nothing at all with no soil in reach; a neighbour whose soil tops one row lower
/// (inside the window) is read there, one whose soil lies below the window is not; a side
/// weight of zero keeps only the own column.
#[test]
fn root_access_reads_the_root_box_soil_across_rock_and_soil_edges() {
    // Flat soil, 5 wide: the face at x0 wraps to x4.
    let flat = strip(&[Col::Soil(0.5); 5]);
    let got = access(&flat, face(0), 2, 1, 0.5);
    let mut want = Vec::new();
    for y in 1..=2 {
        want.extend([(idx(&flat, 0, y), 1.0), (idx(&flat, 1, y), 0.5), (idx(&flat, 4, y), 0.5)]);
    }
    want.sort_by_key(|e| e.0);
    assert_eq!(got, want, "flat soil, wrapped footprint");
    let mut own = vec![(idx(&flat, 2, 2), 1.0), (idx(&flat, 2, 1), 1.0)];
    own.sort_by_key(|e| e.0);
    assert_eq!(access(&flat, face(2), 2, 1, 0.0), own, "side weight 0");

    // Rock between soil and void: x0 soil, x1 rock, x2 void, x3 rock, x4 void.
    let edge = strip(&[Col::Soil(0.5), Col::Rock, Col::Void, Col::Rock, Col::Void]);
    let mut beside = vec![(idx(&edge, 0, 2), 0.5), (idx(&edge, 0, 1), 0.5)];
    beside.sort_by_key(|e| e.0);
    assert_eq!(access(&edge, face(1), 2, 1, 0.5), beside, "a rock face drinks from the soil beside it");
    assert!(access(&edge, face(3), 2, 1, 0.5).is_empty(), "bare rock with no soil in reach: nothing");

    // A step: x1's soil tops at y = 1 (one row under the face at y = 2: inside a 2-deep
    // window), x3's only at y = 0 bedrock level (none: bedrock is no soil), x2 the face.
    let mut step = empty_strip(4);
    for y in 1..=2 {
        fill(&mut step, 2, y, Material::Soil, 0.3);
    }
    fill(&mut step, 1, 1, Material::Soil, 0.3);
    let got = access(&step, face(2), 2, 1, 0.5);
    let mut want = vec![(idx(&step, 2, 2), 1.0), (idx(&step, 2, 1), 1.0), (idx(&step, 1, 1), 0.5)];
    want.sort_by_key(|e| e.0);
    assert_eq!(got, want, "the lower neighbour read inside the window, the bare one not");
    assert_eq!(access(&step, face(2), 1, 1, 0.5), vec![(idx(&step, 2, 2), 1.0)], "a 1-deep window misses the lower soil");
}

/// **A cell drinks from the wet column beside it, through the step** (Astra §9): a
/// cushion on a rock face between a wet soil column and one at the wilting point reads the
/// weighted mean of the reached cells (own column has none) and draws its water only from
/// the wet column's soil; the same cushion on rock with no soil in reach reads nothing and
/// drinks nothing.
#[test]
fn a_rock_cushion_drinks_from_the_wet_pocket_beside_it_and_from_nothing_on_bare_rock() {
    let mut c = field_config();
    c.groundcover_root_side_weight = 0.5;
    {
        let k = c.species_mut(CUSHION);
        k.rooting_depth = 2;
        k.rooting_radius = 1;
        k.transpiration_m_per_s = 1e-4;
        k.wilt_water = 0.0;
        k.full_water = 2.0;
        k.dark_damp = 0.0;
        k.water_depth_min_m = 0.0;
    }
    // x0 wet soil, x1 rock (the cushion), x2 soil at the wilting point, x3 void.
    let a_wet = 0.8;
    let mut world = strip(&[Col::Soil(a_wet), Col::Rock, Col::Soil(0.0), Col::Void]);
    let wet_before = world.view().pore_at(0, 2, 0);
    let wet_below = world.view().pore_at(0, 1, 0);
    let dry_before = world.view().pore_at(2, 2, 0);
    let mut flora = Flora::new(c.clone());
    assert!(seed(&mut flora, &world, face(1), CUSHION, c.species(CUSHION).wood_max));
    flora.step(&mut world);
    let s = *flora.field.cell_at(face(1)).unwrap().stock(CUSHION).unwrap();
    // Reached: x0's soil (a_wet) and x2's (0), every cell at weight 0.5.
    let mean = (0.5 * a_wet + 0.5 * 0.0) / 1.0;
    let want_mu = c.species(CUSHION).moisture_at(mean);
    assert!(close(s.moisture, want_mu, 1e-9), "μ {} from the weighted mean {mean}, want {want_mu}", s.moisture);
    assert!(s.water_m3 > 0.0, "it drank");
    let v = world.view();
    assert!(v.pore_at(0, 2, 0) < wet_before, "the wet pocket's top cell gave water");
    assert_eq!(v.pore_at(2, 2, 0), dry_before, "nothing from the column at the wilting point");
    assert!(v.pore_at(0, 1, 0) < wet_below, "the cell under it, in the root box, gave water too");

    // Own column weighs 1, the other 0.5: turf on soil at the wilting point beside a wet
    // column and a void reads (1 · 0 + 0.5 · a_wet) / 1.5, not the even mean a_wet / 2.
    let mut c2 = c.clone();
    {
        let t = c2.species_mut(TURF);
        t.rooting_depth = 2;
        t.rooting_radius = 1;
        t.wilt_water = 0.0;
        t.full_water = 2.0;
        t.dark_damp = 0.0;
        t.water_depth_min_m = 0.0;
    }
    let mut side = strip(&[Col::Soil(a_wet), Col::Soil(0.0), Col::Void]);
    let mut flora = Flora::new(c2.clone());
    assert!(seed(&mut flora, &side, face(1), TURF, c2.species(TURF).wood_max));
    flora.step(&mut side);
    let s = *flora.field.cell_at(face(1)).unwrap().stock(TURF).unwrap();
    let mean = (1.0 * 0.0 + 0.5 * a_wet) / 1.5;
    let want_mu = c2.species(TURF).moisture_at(mean);
    assert!(close(s.moisture, want_mu, 1e-9), "μ {} from the weighted mean {mean}, want {want_mu}", s.moisture);

    // Bare rock: x0 void, x1 rock (the cushion), x2 void.
    let mut bare = strip(&[Col::Void, Col::Rock, Col::Void]);
    let mut flora = Flora::new(c.clone());
    assert!(seed(&mut flora, &bare, face(1), CUSHION, c.species(CUSHION).wood_max));
    flora.step(&mut bare);
    let s = *flora.field.cell_at(face(1)).unwrap().stock(CUSHION).unwrap();
    assert_eq!(s.moisture, 0.0, "no soil in reach: no moisture");
    assert_eq!(s.water_m3, 0.0, "no soil in reach: no drink");
    assert_eq!(flora.ledger.transpired_m3, 0.0);
}
