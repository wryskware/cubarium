//! **The ground-cover field's spread, seeds and succession** (GROUNDCOVER-2,
//! `design/groundcover-field-plan-2026-10-18.md` §3.3 items 5–8, §3.4, §9 extinction
//! tails): the independent test pass, written from the plan's rules and the module's stated
//! contract, not from its output.
//!
//! Every knob a test leans on is set in that test (`field_config` and the lines after it);
//! no default is read back as an expected value. Expected values are hand arithmetic on
//! those settings (one face per minimum package, `free + takeable`, pro-rata shares, a
//! cohort's mean residence by quadrature) or invariants (conservation, cover accounting,
//! order). Randomised cases use a seeded splitmix stream; nothing reads the clock.
//!
//! Fixtures: hand-built cells driven through the module's own steps (`fits`, `place`,
//! `plan`, `dispatch`, `merge_seeds`, `Window`), and one-slab soil strips (`voxel_m` 1 m)
//! stepped through [`Flora::step`] for at most a few hundred ticks; the world is never
//! stepped.

use std::collections::BTreeMap;

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Materials, World};

use super::*;

#[path = "gc_slice_independent_tests.rs"]
mod gc_slice_independent_tests;
#[path = "gc_slice_fix_tests.rs"]
mod gc_slice_fix_tests;
use crate::{Carrier, Command, DeathCause, Dispersal, Flora, FloraConfig, FloraLedger, Ground, SeedCohort, Site, Species, Stand};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const CUSHION: Species = Species::Stonecushion;
const COVERS: [Species; 3] = [TURF, PAD, CUSHION];
const WOODY: Species = Species::Bloomcrown;
const TREE: Species = Species::Vaulttree;

// ------------------------------------------------------------------ fixtures

/// A seeded splitmix64 stream for the randomised cases.
struct Sm(u64);

impl Sm {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// The field on, every field knob this file leans on set here, each check due every tick
/// (`seed_check_s` one tick), and the covers' own clocks off unless a test turns them on:
/// no curing, no propagules, no burrs; one minimum package per seed.
fn field_config() -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: true,
        groundcover_cover_min: 0.05,
        groundcover_founder_cover: 1.0,
        seed_check_s: DT,
        ..FloraConfig::default()
    };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
        sc.burr_pickup = 0.0;
        sc.seed_mass = 1;
    }
    c
}

/// A stock of `species` holding `cover` of a `faces`-face cell, its base at `fill` of the
/// occupied area's `wood_max`, half its foliage and reserve capacities, tissue mineral.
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

fn cell(site: Site, faces: u32, mut stocks: Vec<CoverStock>) -> FieldCell {
    stocks.sort_by_key(|s| s.species);
    FieldCell { site, faces, stocks }
}

fn field_of(mut cells: Vec<FieldCell>) -> GroundCover {
    cells.sort_by_key(|c| c.site);
    let mut f = GroundCover::default();
    f.cells = cells;
    f.reindex();
    f
}

fn cover_of(f: &GroundCover, site: Site, s: Species) -> f64 {
    f.cell_at(site).and_then(|c| c.stock(s)).map_or(0.0, |s| s.cover)
}

/// Organic, mineral and energy on the ground's dead pools and site pools.
fn ground_totals(ground: &[Ground]) -> (f64, f64, f64) {
    ground.iter().fold((0.0, 0.0, 0.0), |(o, m, e), g| {
        (
            o + g.litter + g.dead_wood,
            m + g.mineral + g.litter_mineral + g.dead_wood_mineral,
            e + g.litter_energy + g.dead_wood_energy,
        )
    })
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-9)
}

/// The flora's held organic, mineral and energy against the ledger's expectation.
fn books(flora: &Flora) -> [(f64, f64); 3] {
    let v = flora.view();
    [
        (v.organic(), v.ledger.expected_organic()),
        (v.mineral(), v.ledger.expected_mineral()),
        (v.energy(), v.ledger.expected_energy()),
    ]
}

fn assert_closes(flora: &Flora, when: &str) {
    for ((held, expected), what) in books(flora).into_iter().zip(["organic", "mineral", "energy"]) {
        assert!(
            (held - expected).abs() <= 1e-9 * held.abs().max(1e-6),
            "{when}: flora {what} holds {held}, the ledger expects {expected}"
        );
    }
}

/// **Cover accounting with spread**: founded + runner-gained + seed-gained − lost under
/// every cause − removed by edits = what stands, per species, in faces.
fn assert_cover_accounts(f: &GroundCover, l: &FloraLedger, when: &str) {
    for s in COVERS {
        let k = s.index();
        let lost: f64 = (0..DeathCause::COUNT).map(|c| l.cover_lost[c][k]).sum();
        let book = l.cover_founded[k] + l.cover_runner[k] + l.cover_seeded[k] - lost - l.cover_removed[k];
        let standing = f.totals(s).faces;
        assert!(
            (book - standing).abs() <= 1e-9 * standing.max(1.0),
            "{when}: {s:?} founded {} + runner {} + seeded {} − lost {lost} − removed {} = {book} ≠ standing {standing}",
            l.cover_founded[k],
            l.cover_runner[k],
            l.cover_seeded[k],
            l.cover_removed[k]
        );
    }
}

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

/// One column per entry: `Some((top, a))` is soil at `y = 1..=top` at available water `a`
/// (its support face at `y = top`); `None` is no solid at all (no support face).
fn columns(cols: &[Option<(u32, f64)>]) -> World {
    let mut w = empty_strip(cols.len() as u32);
    for (x, col) in cols.iter().enumerate() {
        let x = x as i64;
        match *col {
            Some((top, a)) => {
                for y in 1..=top {
                    fill(&mut w, x, y, Material::Soil, soil_pore_at(a));
                }
            }
            None => {
                w.apply(WorldCommand::SetMaterial { x, y: 0, z: 0, material: Material::Air });
            }
        }
    }
    w
}

/// Soil to `y = 2` at available water `a` in every column.
fn strip(cols: &[f64]) -> World {
    columns(&cols.iter().map(|&a| Some((2, a))).collect::<Vec<_>>())
}

fn face(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

fn seed(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) -> bool {
    flora.apply(world, Command::SeedOnFace { site, species, wood })
}

/// Seed density of a field species put on `site` from outside, booked as seeded.
fn put_seed(flora: &mut Flora, site: Site, species: Species, organic: f64) {
    let sc = flora.config.species(species).clone();
    let mineral = sc.n_tissue * organic;
    add_seed(&mut flora.field, site, species, organic, mineral);
    flora.ledger.seeded_organic_in += organic;
    flora.ledger.seeded_mineral_in += mineral;
    flora.ledger.seeded_energy_in += sc.energy_density * organic;
}

fn seed_at(f: &GroundCover, site: Site, s: Species) -> f64 {
    f.seeds().iter().find(|d| d.site == site && d.species == s).map_or(0.0, |d| d.organic)
}

/// The runner targets `plan` sends from the field as it stands at `tick`.
fn runner_targets(flora: &Flora, world: &World, ground: &[Ground], tick: u64) -> Vec<(Site, Site)> {
    let view = world.view();
    let mut sky = Vec::new();
    let mut ctx = Ctx {
        config: &flora.config,
        view: &view,
        stands: &flora.stands,
        sky: &mut sky,
        daylight: world.life_daylight(),
        tick,
        gates: FxHashMap::default(),
    };
    let window = Window { last: tick, span: 1, period: 1 };
    let mut ledger = FloraLedger::default();
    plan(&mut ctx, &flora.field, ground, &mut ledger, window, &crate::spread::Active::all())
        .into_iter()
        .filter_map(|s| match s.to {
            Move::Runner(to) => Some((s.from, to)),
            _ => None,
        })
        .collect()
}

fn gate_of(flora: &Flora, world: &World, site: Site, species: Species) -> Establish {
    let view = world.view();
    let mut sky = Vec::new();
    establishes(&view, &mut sky, &flora.ground, &flora.stands, &flora.config, site, species, world.life_daylight())
}

// ------------------------------------------------------------------ 1, 6: room and displacement (core)

/// **Spread never exceeds the receiver's room, and takes only what it may** (plan 3.3.5,
/// 3.3.7). Seeded random cells (0–3 covers, totals up to full, 1- or 4-face), a random
/// species placing 1–6 minimum packages, and a random set of covers it may take:
/// - `fits` answers `min(packages / faces, free + takeable, 1)` — one face per minimum
///   package, capped by the room — and refuses exactly when that is zero, or under
///   `groundcover_cover_min` on a face the species does not hold;
/// - after `place`: the placed cover rose by that gain, total cover ≤ 1, covers it may not
///   take are untouched, covers it may take lost at least their pro-rata share of what the
///   free room lacked (and nothing when the free room sufficed), every loss is booked
///   `Displaced` in faces, and organic, mineral and energy are conserved into the ground.
#[test]
fn spread_never_exceeds_room_and_displaces_only_takeable_covers_pro_rata() {
    let c = field_config();
    let cover_min = c.groundcover_cover_min;
    let site = face(0);
    let mut rng = Sm(0x5EED_0001);
    let (mut placed, mut refused, mut displacing) = (0, 0, 0);
    for case in 0..600 {
        let faces = if rng.below(3) == 0 { 4 } else { 1 };
        // Pre-existing covers, each at least cover_min (the viability rule's world).
        let total = if rng.below(4) == 0 { 1.0 } else { rng.unit() };
        let mut present: Vec<(Species, f64)> = Vec::new();
        let weights: Vec<f64> = COVERS.iter().map(|_| if rng.below(2) == 0 { rng.unit() } else { 0.0 }).collect();
        let wsum: f64 = weights.iter().sum();
        if wsum > 0.0 {
            for (s, w) in COVERS.iter().zip(&weights) {
                let cv = total * w / wsum;
                if cv >= cover_min {
                    present.push((*s, cv));
                }
            }
        }
        let stocks: Vec<CoverStock> = present.iter().map(|&(s, cv)| stock(&c, s, cv, faces, 0.8)).collect();
        let mut field = field_of(if stocks.is_empty() && rng.below(2) == 0 {
            Vec::new()
        } else {
            vec![cell(site, faces, stocks)]
        });
        let faces_f = f64::from(field.cell_at(site).map_or(1, |c| c.faces));
        let species = COVERS[rng.below(3) as usize];
        let sc = c.species(species).clone();
        let k = 1 + rng.below(6);
        let organic = package_of(&sc) * k as f64;
        let mineral = sc.n_tissue * organic;
        let mask: Vec<Species> = COVERS.iter().copied().filter(|_| rng.below(2) == 0).collect();
        let takes = |s: Species| mask.contains(&s);

        // The spec's room, from the cell before.
        let before: Vec<(Species, f64)> = field
            .cell_at(site)
            .map(|c| c.stocks.iter().map(|s| (s.species, s.cover)).collect())
            .unwrap_or_default();
        let held: f64 = before.iter().map(|p| p.1).sum();
        let free = (1.0 - held).max(0.0);
        let takeable: f64 = before.iter().filter(|p| p.0 != species && takes(p.0)).map(|p| p.1).sum();
        let holds = before.iter().any(|p| p.0 == species);
        let want = k as f64 / faces_f;
        let gain = want.min(free + takeable).min(1.0);
        let expect_none = !(gain > 0.0) || (!holds && gain < cover_min);

        let got = fits(&c, &field, site, species, organic, &takes);
        let when = format!("case {case}: {species:?} ×{k} on {before:?} ({faces_f} faces), takes {mask:?}");
        match got {
            None => {
                assert!(expect_none, "{when}: refused, but the room gives {gain}");
                refused += 1;
                continue;
            }
            Some(g) => {
                assert!(!expect_none, "{when}: fits {g}, but the room refuses (gain {gain})");
                assert!(close(g, gain, 1e-12), "{when}: fits {g}, room says {gain}");
            }
        }
        placed += 1;
        let mut ground = vec![Ground::new(site, 0.0)];
        let mut ledger = FloraLedger::default();
        let (fo, fm, fe) = field.stocks(&c);
        let (go, gm, ge) = ground_totals(&ground);
        let gained = place(&c, &mut field, &mut ground, &mut ledger, site, species, organic, mineral, &takes, DeathCause::Displaced);
        assert!(close(gained, gain * faces_f, 1e-12), "{when}: place says {gained} faces, room says {}", gain * faces_f);

        let after = field.cell_at(site).expect("a cell after rooting");
        let sum: f64 = after.stocks.iter().map(|s| s.cover).sum();
        assert!(sum <= 1.0 + 1e-12, "{when}: total cover {sum} > 1");
        let old_mine = before.iter().find(|p| p.0 == species).map_or(0.0, |p| p.1);
        assert!(close(cover_of(&field, site, species), old_mine + gain, 1e-12), "{when}: placed cover");
        let need = (gain - free).max(0.0);
        if need > 1e-12 {
            displacing += 1;
        }
        let mut lost_total = 0.0;
        for &(s, old) in before.iter().filter(|p| p.0 != species) {
            let new = cover_of(&field, site, s);
            let lost = old - new;
            let booked = ledger.cover_lost[DeathCause::Displaced.index()][s.index()];
            if !takes(s) {
                assert_eq!(new, old, "{when}: {s:?} may not be taken, cover {old} → {new}");
                assert_eq!(booked, 0.0, "{when}: {s:?} booked displaced");
                continue;
            }
            if need <= 1e-12 {
                assert!(close(new, old, 1e-12), "{when}: free room sufficed, yet {s:?} lost {lost}");
            } else {
                let share = need * old / takeable;
                assert!(lost >= share - 1e-12, "{when}: {s:?} lost {lost}, its pro-rata share is {share}");
                assert!(new == 0.0 || close(lost, share, 1e-9), "{when}: {s:?} lost {lost} ≠ share {share} yet lives");
            }
            assert!(close(booked, lost * faces_f, 1e-9), "{when}: {s:?} lost {lost} cover, booked {booked} faces");
            lost_total += lost;
        }
        assert!(lost_total >= need - 1e-12, "{when}: covers gave {lost_total}, the room lacked {need}");
        let (fo2, fm2, fe2) = field.stocks(&c);
        let (go2, gm2, ge2) = ground_totals(&ground);
        let e_pkg = sc.energy_density * organic;
        assert!(close(fo2 + go2, fo + go + organic, 1e-12), "{when}: organic");
        assert!(close(fm2 + gm2, fm + gm + mineral, 1e-12), "{when}: mineral");
        assert!(close(fe2 + ge2, fe + ge + e_pkg, 1e-12), "{when}: energy");
    }
    assert!(placed > 100 && refused > 20 && displacing > 20, "fixture coverage: {placed} placed, {refused} refused, {displacing} displacing");
}

/// **Hand-worked rooting** (plan 3.3.5/3.3.7, module docs): a minimum package holds one
/// face; free room goes first; a full foreign cover the species may not take refuses it;
/// a sliver under `groundcover_cover_min` on a face it does not hold refuses it (no remnant),
/// while a species already holding the face may fill any sliver.
#[test]
fn hand_worked_rooting_cases() {
    let mut c = field_config();
    {
        let t = c.species_mut(TURF);
        t.runners_overtop = true;
        t.overtop_covers = vec![PAD];
    }
    let pkg = package_of(c.species(TURF));
    let site = face(0);
    let runner = |s: Species| runner_may_take(&c, TURF, s);
    let fits_on = |cells: Vec<FieldCell>| fits(&c, &field_of(cells), site, TURF, pkg, &runner);

    // Bare face: one face of turf.
    assert_eq!(fits(&c, &GroundCover::default(), site, TURF, pkg, &runner), Some(1.0));
    // A full cushion: turf may not take it.
    assert_eq!(fits_on(vec![cell(site, 1, vec![stock(&c, CUSHION, 1.0, 1, 0.8)])]), None);
    // Pad 0.98: a 0.02 sliver, and pad is takeable — so the full face.
    assert_eq!(fits_on(vec![cell(site, 1, vec![stock(&c, PAD, 0.98, 1, 0.8)])]), Some(1.0));
    // Cushion 0.98: a 0.02 sliver under cover_min 0.05 and nothing takeable: refused.
    assert_eq!(fits_on(vec![cell(site, 1, vec![stock(&c, CUSHION, 0.98, 1, 0.8)])]), None);
    // Turf already holds 0.3 beside cushion 0.69: the 0.01 sliver is its to fill.
    let g = fits_on(vec![cell(site, 1, vec![stock(&c, TURF, 0.3, 1, 0.8), stock(&c, CUSHION, 0.69, 1, 0.8)])]);
    assert!(g.is_some_and(|g| close(g, 0.01, 1e-9)), "holding turf fills the sliver: {g:?}");

    // Pad 0.6 on one face: turf takes the free 0.4 and all 0.6 of the pad, which dies.
    let mut field = field_of(vec![cell(site, 1, vec![stock(&c, PAD, 0.6, 1, 0.8)])]);
    let mut ground = vec![Ground::new(site, 0.0)];
    let mut ledger = FloraLedger::default();
    let sc = c.species(TURF).clone();
    let gained = place(&c, &mut field, &mut ground, &mut ledger, site, TURF, pkg, sc.n_tissue * pkg, &runner, DeathCause::Displaced);
    assert!(close(gained, 1.0, 1e-12));
    assert!(close(cover_of(&field, site, TURF), 1.0, 1e-12));
    assert!(field.cell_at(site).unwrap().stock(PAD).is_none(), "the pad gave all its cover");
    assert!(close(ledger.cover_lost[DeathCause::Displaced.index()][PAD.index()], 0.6, 1e-12));

    // The same pad on a four-face cell: a minimum package wants a quarter, the free 0.4
    // holds it, and the pad is untouched.
    let mut field = field_of(vec![cell(site, 4, vec![stock(&c, PAD, 0.6, 4, 0.8)])]);
    let mut ledger = FloraLedger::default();
    let gained = place(&c, &mut field, &mut ground, &mut ledger, site, TURF, pkg, sc.n_tissue * pkg, &runner, DeathCause::Displaced);
    assert!(close(gained, 1.0, 1e-12), "a quarter of four faces: {gained}");
    assert!(close(cover_of(&field, site, TURF), 0.25, 1e-12));
    assert_eq!(cover_of(&field, site, PAD), 0.6);
    assert_eq!(ledger.cover_lost[DeathCause::Displaced.index()][PAD.index()], 0.0);
}

/// **Displacement only where turf's gates pass, and only of `overtop_covers`** (plan 3.3.7,
/// 3.3.5's receiver gates). A turf donor between two full pad faces, one wet (turf's gates
/// pass) and one dry (its `establish_water_min` fails): runners go to the wet pad face and
/// never the dry one or its own full face; with pad not in `overtop_covers`, or
/// `runners_overtop` off, they go nowhere. Dispatched, the wet face's pad gives exactly the
/// cover the turf gains, booked `Displaced`; the dry face's pad is untouched.
#[test]
fn runners_displace_pad_only_where_turf_gates_pass_and_only_listed_covers() {
    let world = strip(&[0.9, 0.9, 0.0, 0.9, 0.9]);
    let arm = |overtop: bool, list: Vec<Species>| {
        let mut c = field_config();
        {
            let t = c.species_mut(TURF);
            t.clonal_share = 1.0;
            t.runner_reach = 1;
            t.runners_overtop = overtop;
            t.overtop_covers = list;
            t.establish_water_min = 0.5;
            // Its own column only, so the dry face reads its own dry soil.
            t.rooting_radius = 0;
        }
        let mut flora = Flora::new(c.clone());
        let pkg = package_of(c.species(TURF));
        let mut donor = stock(&c, TURF, 1.0, 1, 0.8);
        donor.parcel = MAX_PACKAGES_PER_CHECK as f64 * pkg;
        flora.field = field_of(vec![
            cell(face(0), 1, vec![stock(&c, PAD, 1.0, 1, 0.8)]),
            cell(face(1), 1, vec![donor]),
            cell(face(2), 1, vec![stock(&c, PAD, 1.0, 1, 0.8)]),
        ]);
        flora.ground = (0..3).map(|x| Ground::new(face(x), 1.0)).collect();
        flora
    };
    let flora = arm(true, vec![PAD]);
    assert_eq!(gate_of(&flora, &world, face(0), TURF), Establish::Yes, "fixture: turf's gates pass on wet x0");
    assert_eq!(gate_of(&flora, &world, face(2), TURF), Establish::Gates, "fixture: turf's gates fail on dry x2");
    let mut to_wet = 0;
    for tick in 0..20 {
        for (_, to) in runner_targets(&flora, &world, &flora.ground, tick) {
            assert_ne!(to, face(2), "tick {tick}: a runner sent onto the face where turf's gates fail");
            assert_ne!(to, face(1), "tick {tick}: a runner sent onto its own full face");
            to_wet += usize::from(to == face(0));
        }
    }
    assert!(to_wet > 0, "control: runners take the wet pad face");
    for (overtop, list, what) in [(true, vec![CUSHION], "pad not listed"), (false, vec![PAD], "runners_overtop off")] {
        let f = arm(overtop, list);
        for tick in 0..20 {
            assert!(runner_targets(&f, &world, &f.ground, tick).is_empty(), "{what}: tick {tick} sent a runner");
        }
    }

    // Dispatch one tick's plan.
    let mut flora = flora;
    let tick = (0..20).find(|&t| runner_targets(&flora, &world, &flora.ground, t).iter().any(|p| p.1 == face(0))).unwrap();
    let view = world.view();
    let mut sky = Vec::new();
    let Flora { config, stands, field, ground, ledger, .. } = &mut flora;
    let mut ctx = Ctx { config, view: &view, stands, sky: &mut sky, daylight: 1.0, tick, gates: FxHashMap::default() };
    let sends = plan(&mut ctx, field, ground, ledger, Window { last: tick, span: 1, period: 1 }, &crate::spread::Active::all());
    dispatch(config, field, ground, ledger, &sends);
    let turf0 = cover_of(field, face(0), TURF);
    assert!(turf0 > 0.0, "the runner rooted on the wet pad face");
    let pad_lost = ledger.cover_lost[DeathCause::Displaced.index()][PAD.index()];
    assert!(close(pad_lost, turf0, 1e-12), "pad lost {pad_lost} faces, turf gained {turf0}");
    assert!(close(1.0 - cover_of(field, face(0), PAD), turf0, 1e-12));
    assert_eq!(cover_of(field, face(2), PAD), 1.0, "the dry face's pad is untouched");
}

// ------------------------------------------------------------------ 5: reach

/// **A runner roots only within `runner_reach` and one voxel of height** (plan 3.3.5,
/// `seeds::support_near`). Columns of uneven height round a donor; over many checks every
/// runner target is a support face within the reach (ring-wrapped) and within one voxel of
/// the donor's face, a face two voxels up is never taken, and every face the rule allows is
/// taken at some check (control).
#[test]
fn runners_root_only_within_reach_and_one_voxel_of_height() {
    // Tops: x3 two voxels above the donor at x4; x2 one above; x5 one below.
    let tops = [2u32, 2, 3, 4, 2, 1, 2, 3, 2];
    let world = columns(&tops.iter().map(|&t| Some((t, 0.8))).collect::<Vec<_>>());
    let width = tops.len() as i64;
    let home = Site { x: 4, y: tops[4], z: 0 };
    for reach in [1u32, 2] {
        let mut c = field_config();
        {
            let t = c.species_mut(TURF);
            t.clonal_share = 1.0;
            t.runner_reach = reach;
        }
        let mut flora = Flora::new(c.clone());
        let mut donor = stock(&c, TURF, 0.5, 1, 0.8);
        donor.parcel = MAX_PACKAGES_PER_CHECK as f64 * package_of(c.species(TURF));
        flora.field = field_of(vec![cell(home, 1, vec![donor])]);
        flora.ground = (0..tops.len() as u32).map(|x| Ground::new(Site { x, y: tops[x as usize], z: 0 }, 1.0)).collect();
        let allowed: Vec<Site> = (0..width)
            .filter_map(|x| {
                let dx = (x - i64::from(home.x)).rem_euclid(width);
                let dx = dx.min(width - dx);
                let top = tops[x as usize];
                (dx <= i64::from(reach) && top.abs_diff(home.y) <= 1).then_some(Site { x: x as u32, y: top, z: 0 })
            })
            .collect();
        let mut hit: Vec<Site> = Vec::new();
        for tick in 0..60 {
            for (from, to) in runner_targets(&flora, &world, &flora.ground, tick) {
                assert_eq!(from, home);
                assert!(allowed.contains(&to), "reach {reach}, tick {tick}: runner to {to:?}, outside {allowed:?}");
                assert_ne!(to.x, 3, "a runner climbed two voxels");
                if !hit.contains(&to) {
                    hit.push(to);
                }
            }
        }
        for s in &allowed {
            assert!(hit.contains(s), "reach {reach}: control: allowed face {s:?} never taken (hit {hit:?})");
        }
    }
}

// ------------------------------------------------------------------ 5, 8: recolonisation and extinction tails

/// The world for the recolonisation arms: a turf donor at x0, no support at x1 and x3–x5,
/// the cleared target face at x2 (two columns away). Turf's seeds are water-borne, so on a
/// strip with no standing water every seed is litter under its parent: only runners move it.
fn recolonise_world() -> World {
    columns(&[Some((2, 0.7)), None, Some((2, 0.7)), None, None, None])
}

fn recolonise_config(reach: u32) -> FloraConfig {
    let mut c = field_config();
    let t = c.species_mut(TURF);
    t.propagule_rate = 0.5;
    t.clonal_share = 0.5;
    t.runner_reach = reach;
    t.dispersal = Dispersal::Water;
    c
}

/// **A cleared patch recolonises only from a real neighbour within `runner_reach`** (plan
/// §9 extinction tails, 3.3.5): with the nearest donor two columns off, reach 1 leaves the
/// cleared face bare for the whole run though the donor makes packages; reach 2 roots it
/// (control). Books close every tick.
#[test]
fn a_cleared_patch_recolonises_only_from_a_neighbour_within_reach() {
    for reach in [1u32, 2] {
        let mut world = recolonise_world();
        let mut flora = Flora::new(recolonise_config(reach));
        let wood = flora.config.species(TURF).wood_max;
        assert!(seed(&mut flora, &world, face(0), TURF, wood));
        assert!(seed(&mut flora, &world, face(2), TURF, wood));
        assert!(flora.apply(&world, Command::Clear { x: 2, z: 0 }), "fixture: clear the target face");
        let mut rooted = None;
        for tick in 0..300 {
            flora.step(&mut world);
            assert_closes(&flora, &format!("reach {reach}, tick {tick}"));
            assert_cover_accounts(&flora.field, &flora.ledger, &format!("reach {reach}, tick {tick}"));
            if rooted.is_none() && cover_of(&flora.field, face(2), TURF) > 0.0 {
                rooted = Some(tick);
            }
        }
        let l = &flora.ledger;
        assert!(l.propagule_funded[TURF.index()] > 0.0, "reach {reach}: fixture: the donor made packages");
        assert_eq!(seed_at(&flora.field, face(2), TURF), 0.0, "reach {reach}: no seed reached x2");
        match reach {
            1 => assert!(rooted.is_none(), "reach 1: x2 recolonised with no neighbour in reach"),
            _ => assert!(rooted.is_some(), "reach 2: control: the donor's runners root on x2"),
        }
    }
}

/// The mean residence of a seed under attrition `a` and expiry at `t`: `∫₀ᵀ e^{−a s} ds`,
/// by composite Simpson on 20 000 panels (or `1/a` with no expiry). Independent of the
/// module's closed form.
fn mean_residence(a: f64, t: f64) -> f64 {
    if !t.is_finite() {
        return 1.0 / a;
    }
    let n = 20_000;
    let h = t / n as f64;
    let f = |s: f64| (-a * s).exp();
    let mut sum = f(0.0) + f(t);
    for i in 1..n {
        sum += f(i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

/// **The seed density decays at the rate whose mean residence is a cohort's** (plan 3.2):
/// `1 / seed_decay_per_s` equals `∫₀ᵀ e^{−a s} ds` for attrition `a` and expiry `T`,
/// including no attrition (`T`) and no expiry (`1/a`).
#[test]
fn seed_decay_rate_gives_a_cohorts_mean_residence() {
    let mut sc = FloraConfig::default().species(TURF).clone();
    for (a, t) in [(1e-4, 3600.0), (0.2, 4.0), (5e-6, 86_400.0), (2.0, 0.5), (0.0, 600.0), (0.01, f64::INFINITY)] {
        sc.seed_attrition_per_s = a;
        sc.seed_max_age_s = t;
        let m = if a == 0.0 { t } else { mean_residence(a, t) };
        let k = seed_decay_per_s(&sc);
        assert!(close(1.0 / k, m, 1e-9), "a {a}, T {t}: 1/k = {} s, a cohort stays {m} s", 1.0 / k);
    }
}

/// **With no neighbour and no viable seed, a cleared face stays gone and its seed density
/// decays to zero** (plan §9 extinction tails, 3.2): ten packages of turf seed on a face
/// whose light gate refuses turf decay by `exp(−k·dt)` at the first check (`k` from a
/// cohort's mean residence), go whole once under half a package, all of it to litter, and
/// no cover ever appears. The same seed where the gates pass comes up as cover (control).
#[test]
fn seed_density_with_no_viable_establishment_decays_to_nothing_and_seed_establishes_where_it_can() {
    let (a, t) = (0.2, 4.0);
    for gates_pass in [false, true] {
        let mut world = strip(&[0.7, 0.7, 0.7]);
        let mut c = field_config();
        {
            let s = c.species_mut(TURF);
            s.seed_attrition_per_s = a;
            s.seed_max_age_s = t;
            if !gates_pass {
                s.establish_light_min = 2.0;
            }
        }
        let mut flora = Flora::new(c.clone());
        let pkg = package_of(c.species(TURF));
        let site = face(1);
        // A founder of another kind books the face's site pool, then is cleared.
        assert!(seed(&mut flora, &world, site, PAD, c.species(PAD).wood_max));
        assert!(flora.apply(&world, Command::Clear { x: 1, z: 0 }));
        put_seed(&mut flora, site, TURF, 10.0 * pkg);
        if !gates_pass {
            assert_eq!(gate_of(&flora, &world, site, TURF), Establish::Gates, "fixture: the light gate refuses");
        }
        let o0 = seed_at(&flora.field, site, TURF);
        let k = 1.0 / mean_residence(a, t);
        let ticks_to_dust = ((20.0f64).ln() / k / DT).ceil() as u64;
        let mut came_up = false;
        for tick in 0..(2 * ticks_to_dust + 10) {
            flora.step(&mut world);
            let when = format!("gates {gates_pass}, tick {tick}");
            assert_closes(&flora, &when);
            if tick == 0 && !gates_pass {
                let want = o0 * (-k * DT).exp();
                let got = seed_at(&flora.field, site, TURF);
                assert!(close(got, want, 1e-9), "{when}: one check's decay left {got}, exp(−k·dt) says {want}");
            }
            came_up |= cover_of(&flora.field, site, TURF) > 0.0;
            if !gates_pass {
                assert!(!came_up, "{when}: cover came up on a face whose gates refuse turf");
            }
        }
        if gates_pass {
            assert!(came_up, "control: the seed comes up where the gates pass");
            assert!(flora.ledger.cover_seeded[TURF.index()] > 0.0);
        } else {
            assert!(
                flora.field.seeds().iter().all(|d| d.site != site),
                "the seed density decayed to nothing: {:?}",
                flora.field.seeds()
            );
            let decayed = flora.ledger.field_seed_decayed[TURF.index()];
            assert!(close(decayed, o0, 1e-9), "all {o0} decayed to litter, booked {decayed}");
            assert!(flora.field.cell_at(site).is_none(), "the cleared face stays gone");
        }
    }
}

// ------------------------------------------------------------------ 8: the window and the merge

/// **A scheduled window visits each face exactly once per period** (module docs, `Window`).
/// Seeded random periods, start ticks and sequences of plant-step spans tiling exactly one
/// period: every one of 200 random sites is due in exactly one window; a span of a period or
/// more makes every site due.
#[test]
fn a_scheduled_window_visits_each_face_once_per_period() {
    let mut rng = Sm(0x5EED_0008);
    for case in 0..300 {
        let period = 1 + rng.below(60);
        let start = if case % 5 == 0 { 0 } else { rng.below(10_000) };
        let mut spans = Vec::new();
        let mut left = period;
        while left > 0 {
            let s = 1 + rng.below(left);
            spans.push(s);
            left -= s;
        }
        let sites: Vec<Site> =
            (0..200).map(|_| Site { x: rng.below(512) as u32, y: rng.below(64) as u32, z: rng.below(512) as u32 }).collect();
        for site in &sites {
            let mut last = start;
            let mut visits = 0;
            for &span in &spans {
                last += span;
                let w = Window { last: last - 1, span, period };
                visits += usize::from(w.due(*site));
            }
            assert_eq!(visits, 1, "case {case}: period {period}, start {start}, spans {spans:?}: {site:?} due {visits}×");
        }
        let whole = Window { last: start + period, span: period + rng.below(3), period };
        assert!(sites.iter().all(|s| whole.due(*s)), "case {case}: a span of a period or more misses a site");
    }
}

/// **Merged seed keeps `(site, species)` order and sums duplicates** (`merge_seeds`,
/// `add_seed`): seeded random sorted banks and unsorted landings with repeats, against a
/// `BTreeMap` oracle; `add_seed` one at a time agrees.
#[test]
fn merged_seed_keeps_order_and_sums_duplicates() {
    let mut rng = Sm(0x5EED_0088);
    let sp = [TURF, PAD, CUSHION];
    let draw = |rng: &mut Sm| SeedDensity {
        site: Site { x: rng.below(5) as u32, y: rng.below(3) as u32, z: rng.below(2) as u32 },
        species: sp[rng.below(3) as usize],
        organic: 0.5 + rng.unit(),
        mineral: rng.unit(),
    };
    for case in 0..300 {
        let mut oracle: BTreeMap<(Site, Species), (f64, f64)> = BTreeMap::new();
        for _ in 0..rng.below(20) {
            let d = draw(&mut rng);
            let e = oracle.entry((d.site, d.species)).or_default();
            e.0 += d.organic;
            e.1 += d.mineral;
        }
        let seeds: Vec<SeedDensity> =
            oracle.iter().map(|(&(site, species), &(organic, mineral))| SeedDensity { site, species, organic, mineral }).collect();
        let mut field = GroundCover::default();
        field.seeds = seeds.clone();
        field.reindex();
        let mut merged = field.clone();
        let new: Vec<SeedDensity> = (0..rng.below(30)).map(|_| draw(&mut rng)).collect();
        for d in &new {
            let e = oracle.entry((d.site, d.species)).or_default();
            e.0 += d.organic;
            e.1 += d.mineral;
            add_seed(&mut field, d.site, d.species, d.organic, d.mineral);
        }
        merge_seeds(&mut merged, new);
        let sorted = |f: &GroundCover| f.seeds_sorted().copied().collect::<Vec<SeedDensity>>();
        for (what, got) in [("merge_seeds", &sorted(&merged)), ("add_seed", &sorted(&field))] {
            assert_eq!(got.len(), oracle.len(), "case {case}: {what} kept {} entries, {} keys", got.len(), oracle.len());
            for (d, (&(site, species), &(o, m))) in got.iter().zip(&oracle) {
                assert_eq!((d.site, d.species), (site, species), "case {case}: {what} out of order");
                assert!(close(d.organic, o, 1e-12) && close(d.mineral, m, 1e-12), "case {case}: {what} sums");
            }
        }
    }
}

// ------------------------------------------------------------------ 2: conservation through every path

/// **fund → parcel → runner / seed / litter conserves organic, mineral and energy, burrs and
/// decay included** (plan 3.3.5–3.3.7): turf and pad founders on a soil strip with fast
/// propagules, turf runners that take pad, short-lived seed, and a carrier walking the strip
/// every tick picking up and dropping turf burrs. After every tick the flora's books close
/// and cover accounts (founded + runner + seeded − lost − removed = standing); every path ran.
#[test]
fn fund_parcel_runner_seed_burr_and_decay_conserve_every_tick() {
    let mut world = strip(&[0.7; 8]);
    let mut c = field_config();
    {
        let t = c.species_mut(TURF);
        t.propagule_rate = 0.5 * (t.wood_max / 0.3);
        t.clonal_share = 0.5;
        t.runner_reach = 1;
        t.runners_overtop = true;
        t.overtop_covers = vec![PAD];
        t.overtop_per_check = 0.5;
        t.burr_pickup = 1.0;
        t.burr_retention_mean_m = 2.0;
        t.seed_attrition_per_s = 0.2;
        t.seed_max_age_s = 4.0;
    }
    {
        let p = c.species_mut(PAD);
        p.propagule_rate = 0.5 * (p.wood_max / 0.2);
        p.clonal_share = 0.3;
        p.seed_attrition_per_s = 0.2;
        p.seed_max_age_s = 4.0;
    }
    c.burr_cap = 4;
    let mut flora = Flora::new(c.clone());
    for (x, s) in [(1, TURF), (3, PAD), (4, PAD), (6, TURF)] {
        assert!(seed(&mut flora, &world, face(x), s, c.species(s).wood_max), "fixture: {s:?} on x{x}");
    }
    assert_closes(&flora, "founded");
    for tick in 0..300u64 {
        let x = (tick % 8) as u32;
        let carrier = Carrier { id: 7, site: face(x), x_m: tick as f64 + 0.5, z_m: 0.5, grounded: true, coat: 1.0 };
        flora.carry_burrs(&world, &[carrier]);
        assert_closes(&flora, &format!("tick {tick} after burrs"));
        flora.step(&mut world);
        let when = format!("tick {tick}");
        assert_closes(&flora, &when);
        assert_cover_accounts(&flora.field, &flora.ledger, &when);
        for cell in flora.field.cells() {
            assert!(cell.free() >= 0.0 && cell.stocks.iter().map(|s| s.cover).sum::<f64>() <= 1.0 + 1e-12, "{when}: {cell:?}");
        }
    }
    let l = &flora.ledger;
    let t = TURF.index();
    for (ok, path) in [
        (l.propagule_funded[t] > 0.0, "funding"),
        (l.cover_runner[t] > 0.0, "turf runners rooted"),
        (l.seeds_landed[t] > 0, "turf seed landed"),
        (l.field_seed_decayed[t] > 0.0, "seed density decayed"),
        (l.burrs_picked[t] > 0, "burrs picked up"),
        (l.burrs_dropped[t] > 0, "burrs dropped"),
        (l.cover_lost[DeathCause::Displaced.index()][PAD.index()] > 0.0, "turf displaced pad"),
    ] {
        assert!(ok, "path not taken: {path}");
    }
}

// ------------------------------------------------------------------ 4: burrs from the field

/// A strip, a turf cell on x1 holding `cover` with its per-face base at `per_face` of
/// `donor_min` and a deep reserve, burrs on (`burr_pickup · coat` 1), and `n` carriers
/// stood on x0 (their first pass: marks only).
fn burr_fixture(cover: f64, per_face: f64, cured: bool, n: u64) -> (World, Flora, Vec<Carrier>) {
    let world = strip(&[0.7, 0.7, 0.7, 0.7]);
    let mut c = field_config();
    {
        let t = c.species_mut(TURF);
        t.burr_pickup = 1.0;
        t.burr_retention_mean_m = 1e-3;
    }
    c.burr_cap = 1;
    let mut flora = Flora::new(c.clone());
    let sc = c.species(TURF);
    let mut s = stock(&c, TURF, cover, 1, 0.5);
    s.wood = per_face * sc.donor_min * cover;
    s.reserve = 1e3;
    s.cured = cured;
    flora.field = field_of(vec![cell(face(1), 1, vec![s])]);
    flora.ground = (0..4).map(|x| Ground::new(face(x), 1.0)).collect();
    let carriers: Vec<Carrier> =
        (0..n).map(|id| Carrier { id: 1000 + id, site: face(0), x_m: 0.5, z_m: 0.5, grounded: true, coat: 1.0 }).collect();
    flora.carry_burrs(&world, &carriers);
    (world, flora, carriers)
}

fn moved(carriers: &[Carrier], x: u32) -> Vec<Carrier> {
    carriers.iter().map(|c| Carrier { site: face(x), x_m: f64::from(x) + 0.5, ..*c }).collect()
}

/// The drift of the books (held − expected) for organic, mineral, energy.
fn drift(flora: &Flora) -> [f64; 3] {
    books(flora).map(|(h, e)| h - e)
}

/// **A burr from a turf cell is picked up with probability `burr_pickup · coat · cover` and
/// lands as seed density** (plan 3.3.6). 2000 carriers stepping onto a turf cell of cover
/// 0.25 and 0.75 pick up within 5σ of that share (the cover factor, not 1); walking on,
/// every burr drops onto the next face as the face's turf seed density — one package each,
/// no turf cohort in the stands' bank — and the books do not drift.
#[test]
fn a_field_burr_is_picked_in_proportion_to_cover_and_lands_as_seed_density() {
    let n = 2000u64;
    for cover in [0.25, 0.75] {
        let (world, mut flora, carriers) = burr_fixture(cover, 2.0, false, n);
        let d0 = drift(&flora);
        flora.carry_burrs(&world, &moved(&carriers, 1));
        let picked = flora.burrs().len() as f64;
        let sigma = (n as f64 * cover * (1.0 - cover)).sqrt();
        assert!(
            (picked - n as f64 * cover).abs() <= 5.0 * sigma,
            "cover {cover}: {picked} of {n} picked up, expected {} ± {}",
            n as f64 * cover,
            5.0 * sigma
        );
        assert!(flora.burrs().iter().all(|b| b.species == TURF && b.from == face(1)));
        let pkg = package_of(flora.config.species(TURF));
        flora.carry_burrs(&world, &moved(&carriers, 2));
        assert!(flora.burrs().is_empty(), "every burr walked past its hold");
        let landed = seed_at(&flora.field, face(2), TURF);
        assert!(close(landed, picked * pkg, 1e-12), "cover {cover}: {landed} seed on x2, {picked} packages dropped");
        let gi = flora.ground.binary_search_by_key(&face(2), |g| g.site).unwrap();
        assert!(flora.ground[gi].seeds.iter().all(|c| c.species != TURF), "a field burr made a stand cohort");
        assert_eq!(flora.ledger.burrs_dropped[TURF.index()] as f64, picked);
        let d1 = drift(&flora);
        for i in 0..3 {
            assert!((d1[i] - d0[i]).abs() <= 1e-9 * books(&flora)[i].0.abs().max(1e-6), "cover {cover}: books drifted");
        }
    }
}

/// **No burr from a field cell below `donor_min` per face, or cured** (plan 3.3.6): the same
/// sure pickup (`burr_pickup · coat · cover` ≥ 1) on a cell whose base per occupied face is
/// 0.9 of `donor_min`, or that is cured, yields no burr and leaves its reserve alone; at
/// 1.1 of `donor_min` it yields one per carrier (control).
#[test]
fn no_field_burr_below_donor_min_or_when_cured() {
    for (per_face, cured, want) in [(0.9, false, false), (2.0, true, false), (1.1, false, true)] {
        let (world, mut flora, carriers) = burr_fixture(1.0, per_face, cured, 50);
        let site = face(1);
        assert_eq!(burr_donor(&flora.config, &flora.field, site).is_some(), want, "burr_donor at {per_face}·donor_min, cured {cured}");
        let reserve0 = flora.field.cell_at(site).unwrap().stocks[0].reserve;
        flora.carry_burrs(&world, &moved(&carriers, 1));
        let picked = flora.burrs().len();
        let reserve = flora.field.cell_at(site).unwrap().stocks[0].reserve;
        if want {
            assert_eq!(picked, carriers.len(), "control: a sure pickup on a green donor");
        } else {
            assert_eq!(picked, 0, "{per_face}·donor_min, cured {cured}: burrs picked");
            assert_eq!(reserve, reserve0, "{per_face}·donor_min, cured {cured}: the reserve paid");
        }
    }
}

// ------------------------------------------------------------------ 3: woody recruits

/// The light a stand on `site` of `species` read in the last step.
fn stand_light(flora: &Flora, site: Site, species: Species) -> f64 {
    flora.stands.iter().find(|s| s.site == site && s.species == species).expect("the stand").light
}

fn turf_light(flora: &Flora, site: Site) -> f64 {
    flora.field.cell_at(site).and_then(|c| c.stock(TURF)).expect("the turf").light
}

/// The (lowest bottom, highest top) of a stand's foliage bands.
fn bands(config: &FloraConfig, stand: &Stand) -> (f64, f64) {
    crate::layer_iter(config, stand, 1.0)
        .filter(|l| l.kind.bears_foliage())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l.band_v[0]), hi.max(l.band_v[1])))
}

/// **The sward shades a woody recruit below it and is shaded by one above it; neither
/// shades across** (plan 3.3.8). One step each, on a full turf face and on the same face
/// bare: a seedling whose crown is under the sward's top reads less light with the turf,
/// and the turf reads the same light with or without it; a tree whose whole crown is over
/// the sward reads the same light with or without the turf, and the turf reads less under
/// it.
#[test]
fn the_sward_shades_a_recruit_below_it_and_a_crown_above_it_shades_the_sward() {
    let site = face(1);
    let c = field_config();
    let run = |turf: bool, other: Option<(Species, f64)>| -> Flora {
        let mut world = strip(&[0.7, 0.7, 0.7]);
        let mut flora = Flora::new(c.clone());
        if turf {
            assert!(seed(&mut flora, &world, site, TURF, c.species(TURF).wood_max));
        }
        if let Some((s, wood)) = other {
            assert!(seed(&mut flora, &world, site, s, wood), "fixture: {s:?} on the face");
        }
        flora.step(&mut world);
        flora
    };
    // Fixture geometry, before any step.
    let probe = {
        let world = strip(&[0.7, 0.7, 0.7]);
        let mut f = Flora::new(c.clone());
        assert!(seed(&mut f, &world, site, TURF, c.species(TURF).wood_max));
        assert!(seed(&mut f, &world, site, WOODY, c.species(WOODY).alive_min));
        assert!(seed(&mut f, &world, face(0), TREE, c.species(TREE).wood_max));
        f
    };
    let sward = crate::groundcover::receivers(&probe.config, &probe.field, &probe.field.members(&crate::spread::Active::all()))[0];
    let (_, sward_top) = bands(&probe.config, &sward);
    let seedling = probe.stands.iter().find(|s| s.species == WOODY).unwrap();
    let tree = probe.stands.iter().find(|s| s.species == TREE).unwrap();
    assert!(bands(&probe.config, seedling).1 < sward_top, "fixture: the seedling's crown is under the sward");
    assert!(bands(&probe.config, tree).0 > sward_top, "fixture: the tree's crown is wholly over the sward");

    let seedling = (WOODY, c.species(WOODY).alive_min);
    let tree = (TREE, c.species(TREE).wood_max);
    let (with, bare, turf_alone) = (run(true, Some(seedling)), run(false, Some(seedling)), run(true, None));
    let (lw, lb) = (stand_light(&with, site, WOODY), stand_light(&bare, site, WOODY));
    assert!(lw < lb, "the sward shades the seedling under it: {lw} with, {lb} bare");
    assert_eq!(turf_light(&with, site), turf_light(&turf_alone, site), "a seedling under the sward shades it");
    let (tw, tb) = (run(true, Some(tree)), run(false, Some(tree)));
    assert_eq!(stand_light(&tw, site, TREE), stand_light(&tb, site, TREE), "the sward shades a crown above it");
    let (sw, sa) = (turf_light(&tw, site), turf_light(&turf_alone, site));
    assert!(sw < sa, "a crown above the sward shades it: {sw} under the tree, {sa} open");
}

/// **A woody seed on a field cell comes up as a recruit and kills nothing** (plan 3.3.8,
/// CONTEST): a bloomcrown bank on a full turf face, the seedling allowed through any cover,
/// comes up within the run as a stand sharing the face; at its sprouting the turf keeps its
/// whole cover, no turf cover is lost under any cause, the recruit is counted, the stand is
/// still there the step after, and the books close.
#[test]
fn a_woody_seed_on_a_field_cell_comes_up_beside_the_sward_and_kills_nothing() {
    let mut world = strip(&[0.7, 0.7, 0.7]);
    let mut c = field_config().drop_seeds_checked_each_tick();
    {
        let w = c.species_mut(WOODY);
        w.overtop_per_check = 1.0;
        w.overtop_covers = Vec::new();
    }
    let mut flora = Flora::new(c.clone());
    let site = face(1);
    assert!(seed(&mut flora, &world, site, TURF, c.species(TURF).wood_max));
    let sc = c.species(WOODY).clone();
    let organic = 4.0 * package_of(&sc);
    let gi = flora.ground.binary_search_by_key(&site, |g| g.site).unwrap();
    flora.ground[gi].seeds.push(SeedCohort { species: WOODY, organic, mineral: sc.n_tissue * organic, bin_start_tick: 0 });
    flora.ledger.seeded_organic_in += organic;
    flora.ledger.seeded_mineral_in += sc.n_tissue * organic;
    flora.ledger.seeded_energy_in += sc.energy_density * organic;
    let cover0 = cover_of(&flora.field, site, TURF);
    let mut born = None;
    for tick in 0..200 {
        flora.step(&mut world);
        assert_closes(&flora, &format!("tick {tick}"));
        if flora.stands.iter().any(|s| s.site == site && s.species == WOODY) {
            born = Some(tick);
            break;
        }
    }
    assert!(born.is_some(), "the woody seed came up on the field cell");
    assert_eq!(cover_of(&flora.field, site, TURF), cover0, "the sward kept its cover at the sprouting");
    let lost: f64 = (0..DeathCause::COUNT).map(|k| flora.ledger.cover_lost[k][TURF.index()]).sum();
    assert_eq!(lost, 0.0, "turf cover lost at a woody sprouting");
    assert!(flora.ledger.recruits[WOODY.index()] >= 1, "the recruit is counted");
    flora.step(&mut world);
    assert!(flora.stands.iter().any(|s| s.site == site && s.species == WOODY), "the recruit was killed after sprouting");
    assert!(flora.field.cell_at(site).and_then(|c| c.stock(TURF)).is_some(), "the sward lives beside it");
    assert_closes(&flora, "after");
}

// ------------------------------------------------------------------ 7: Clear and prune

/// **Clear and prune book `cover_removed`** (the cause line those edits lacked): a Clear of
/// a 0.6-cover turf face books 0.6 faces of turf removed; a terrain edit that takes the pad
/// face's support books its 0.6 faces of pad removed and takes the face's seed density out
/// with it; nothing else is booked removed and the books close.
#[test]
fn clear_and_prune_book_cover_removed() {
    let mut world = strip(&[0.7, 0.7, 0.7]);
    let c = FloraConfig { groundcover_founder_cover: 0.6, ..field_config() };
    let mut flora = Flora::new(c.clone());
    assert!(seed(&mut flora, &world, face(0), TURF, c.species(TURF).wood_max));
    assert!(seed(&mut flora, &world, face(1), PAD, c.species(PAD).wood_max));
    put_seed(&mut flora, face(1), TURF, 3.0 * package_of(c.species(TURF)));
    assert!(flora.apply(&world, Command::Clear { x: 0, z: 0 }));
    let r = flora.ledger.cover_removed;
    assert!(close(r[TURF.index()], 0.6, 1e-12), "Clear booked {} faces of turf removed", r[TURF.index()]);
    assert_eq!(r[PAD.index()], 0.0);
    assert_closes(&flora, "after Clear");
    world.apply(WorldCommand::SetMaterial { x: 1, y: 2, z: 0, material: Material::Air });
    flora.step(&mut world);
    let r = flora.ledger.cover_removed;
    assert!(close(r[PAD.index()], 0.6, 1e-12), "prune booked {} faces of pad removed", r[PAD.index()]);
    assert!(close(r[TURF.index()], 0.6, 1e-12), "prune booked turf removed: {}", r[TURF.index()]);
    assert!(flora.field.cell_at(face(1)).is_none());
    assert!(flora.field.seeds().iter().all(|d| d.site != face(1)), "seed on a face that is gone");
    assert_closes(&flora, "after prune");
    assert_cover_accounts(&flora.field, &flora.ledger, "after prune");
}

/// **A woody seed on a field cell lies under the cover with probability equal to the cover**
/// (plan 3.3.8, the field in the cover's role): 200 identical faces each with turf founded
/// at cover `c` and a bloomcrown bank, the bloomcrown not allowed through any cover; at the
/// first check its seed comes up only where it lies on the free share, so on `1 − c` of the
/// faces within 5σ. With no turf every face sprouts (control: the gates pass).
#[test]
fn a_woody_seed_on_a_field_cell_lies_under_the_cover_in_proportion_to_it() {
    let n = 200u32;
    for cover in [None, Some(0.3), Some(0.8)] {
        let mut world = strip(&vec![0.7; n as usize]);
        let mut c = FloraConfig { groundcover_founder_cover: cover.unwrap_or(1.0), ..field_config() }.drop_seeds_checked_each_tick();
        c.species_mut(WOODY).overtop_per_check = 0.0;
        let mut flora = Flora::new(c.clone());
        let sc = c.species(WOODY).clone();
        let organic = package_of(&sc);
        for x in 0..n {
            let site = face(x);
            if cover.is_some() {
                assert!(seed(&mut flora, &world, site, TURF, c.species(TURF).wood_max));
            } else {
                flora.ground.insert(x as usize, Ground::new(site, c.initial_mineral));
                flora.ledger.seeded_mineral_in += c.initial_mineral;
            }
            let gi = flora.ground.binary_search_by_key(&site, |g| g.site).unwrap();
            flora.ground[gi].seeds.push(SeedCohort { species: WOODY, organic, mineral: sc.n_tissue * organic, bin_start_tick: 0 });
            flora.ledger.seeded_organic_in += organic;
            flora.ledger.seeded_mineral_in += sc.n_tissue * organic;
            flora.ledger.seeded_energy_in += sc.energy_density * organic;
        }
        flora.step(&mut world);
        assert_closes(&flora, &format!("cover {cover:?}"));
        let sprouted = flora.stands.iter().filter(|s| s.species == WOODY).count() as f64;
        let free = 1.0 - cover.unwrap_or(0.0);
        let sigma = (f64::from(n) * free * (1.0 - free)).sqrt();
        assert!(
            (sprouted - f64::from(n) * free).abs() <= 5.0 * sigma,
            "cover {cover:?}: {sprouted} of {n} faces sprouted, expected {} ± {}",
            f64::from(n) * free,
            5.0 * sigma
        );
        if cover.is_some() {
            let lost: f64 = (0..DeathCause::COUNT).map(|k| flora.ledger.cover_lost[k][TURF.index()]).sum();
            assert_eq!(lost, 0.0, "cover {cover:?}: a woody sprouting took turf cover");
        }
    }
}
