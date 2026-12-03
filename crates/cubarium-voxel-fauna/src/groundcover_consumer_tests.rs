//! **Grazers reading the ground-cover field** (GROUNDCOVER-3,
//! `design/groundcover-field-plan-2026-10-18.md` §3.5–3.6, §4, §8 D4): the independent test
//! pass on the fauna side — the mouth's offer, habitat reach against it, the occupancy and
//! the live grid, the feeding cone, and the switch off.
//!
//! The covers' layer profile and refuge are set in this file (`flora_config`), so a cell's
//! edible stock is hand arithmetic on its own state: one mat layer in the row over the
//! support, `max(0, P − refuge · alpha · W)` above its floor. The mouth band is read from the
//! body (`Body::mouth_layers`) and the terrain is built around it, so no body number is
//! assumed either.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, FloraView, Site, Species as Plant, SpeciesConfig};

use crate::senses::{self, CellOccupancy, Fine};
use crate::{Command, Diet, Fauna, FaunaConfig, Food, Founder, StartingStores};

const V: f64 = 0.25;
const H: u32 = 12;
const TURF: Plant = Plant::Springturf;
const REFUGE: f64 = 0.4;
/// The covers' crown radius in metres: half a cell, so every layer disc (GROUNDCOVER-PARITY:
/// a field cell reaches what a stand's disc of its radius reaches) stays on the cell's own
/// column and these hand-built cases read one cell per column.
const CROWN_R: f64 = 0.5 * V;

/// The field on; the covers one mat layer a quarter-cell tall (its disc in the row over the
/// support, half a cell wide: its own column), refuge 0.4, no curing, no seed; `rise` the
/// defence per bite.
fn flora_config(field: bool, rise: f64) -> FloraConfig {
    let mut c = FloraConfig { groundcover_field: field, voxel_m: V, ..FloraConfig::default() };
    for s in [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion] {
        let sc = c.species_mut(s);
        sc.graze_refuge = REFUGE;
        sc.defence_per_bite = rise;
        sc.crown_height_m = [0.0625, 0.0625];
        sc.crown_radius_m = [CROWN_R, CROWN_R];
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
    }
    c
}

/// A strip `width × depth`, soil from `y = 1` to `height(x, z)`.
fn terrain(width: u32, depth: u32, height: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(VoxelConfig { width, height: H, depth, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..width {
            for y in 1..=height(x, z) {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn seed(flora: &mut Flora, world: &World, x: u32, z: u32, species: Plant, wood: f64) -> Site {
    assert!(
        flora.apply(world, FloraCommand::Seed { x: i64::from(x), z, species, wood }),
        "fixture: {species:?} on ({x}, {z})"
    );
    let y = (0..H).rev().find(|&y| world.view().is_support(i64::from(x), y, z)).expect("a support");
    Site { x, y, z }
}

/// The cell's edible stock by hand: its one mat layer above `refuge · alpha · W`.
fn edible_by_hand(fv: &FloraView<'_>, site: Site, species: Plant) -> f64 {
    let s = fv.field.cell_at(site).and_then(|c| c.stock(species)).expect("the cell's stock");
    (s.foliage - REFUGE * fv.config.species(species).alpha * s.wood).max(0.0)
}

fn defence(fv: &FloraView<'_>, site: Site) -> f64 {
    fv.field.cell_at(site).and_then(|c| c.stock(TURF)).map_or(0.0, |s| s.defence)
}

fn browser() -> (crate::FounderPhysiology, crate::Body) {
    let phys = FaunaConfig::default().founder(Founder::Browser).clone();
    let body = phys.adult_body();
    (phys, body)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-12)
}

// ------------------------------------------------------------------ the mouth's offer

/// **The mouth offers the field only on its columns and inside its band; the best
/// `(1 − defence) × edible` wins; a tie goes to the smaller cell** (plan §3.5, D4). Flat
/// ground at the standing height `h` except a low column (its cover's row under the band)
/// and a high one (its row over it), both richer than anything in reach:
/// - a mouth over one column gets that cell, at its hand-computed edible stock;
/// - a richer cell off the mouth's columns, or out of its band, is never offered;
/// - two identical cells: the smaller site, whichever order the columns come in;
/// - a richer cell whose defence is 0.9 offers a tenth of its edible stock and loses to a
///   poorer undefended one;
/// - a diet that takes no foliage gets nothing.
///
/// Catches: the band test dropped (a mouth grazing the cell under a ledge or on a step
/// above it); columns off the mouth read; the defence not weighed; a tie broken by column
/// order (nondeterministic across headings).
#[test]
fn the_mouth_takes_the_field_only_on_its_columns_and_in_its_band() {
    let (_, body) = browser();
    let h = 4u32;
    let band = body.mouth_layers(h, V);
    assert!(!band.is_empty() && *band.start() <= i64::from(h) + 1, "fixture: the band {band:?} holds the row over the ground");
    // A mat sits in the row over its support: low enough that the row is under the band,
    // high enough that it is over it.
    let low = (*band.start() - 2).max(1) as u32;
    let high = *band.end() as u32;
    let heights = move |x: u32, _z: u32| match x {
        6 => low,
        8 => high,
        _ => h,
    };
    let world = terrain(12, 3, heights);
    let view = world.view();
    let mut flora = Flora::new(flora_config(true, 0.9));
    let wmax = flora.config().species(TURF).wood_max;
    let poor = seed(&mut flora, &world, 2, 1, TURF, 0.5 * wmax);
    let tie_a = seed(&mut flora, &world, 3, 1, TURF, wmax);
    let tie_b = seed(&mut flora, &world, 4, 1, TURF, wmax);
    let under = seed(&mut flora, &world, 6, 1, TURF, wmax);
    let over = seed(&mut flora, &world, 8, 1, TURF, wmax);
    let fv = flora.view();
    let diet = Diet::only(Food::Foliage);
    let (e_poor, e_rich) = (edible_by_hand(&fv, poor, TURF), edible_by_hand(&fv, tie_a, TURF));
    assert!(e_poor > 0.0 && e_rich > e_poor, "fixture: {e_poor} < {e_rich}");
    assert_eq!(fv.field.cell_at(tie_a).map(|c| &c.stocks), fv.field.cell_at(tie_b).map(|c| &c.stocks), "fixture: a tie");
    for s in [under, over] {
        assert!(close(edible_by_hand(&fv, s, TURF), e_rich), "fixture: the out-of-band cells are as rich");
    }
    let offer = |cols: &[(i64, u32)]| crate::body::mouth_field_offer(&fv, &view, cols, h, &body, diet);

    let got = offer(&[(2, 1)]).expect("the cell under the mouth");
    assert_eq!((got.0, got.1), (poor, TURF));
    assert!(close(got.2, e_poor) && close(got.3, e_poor), "stock and offer {got:?}, by hand {e_poor}");
    assert_eq!(offer(&[(2, 1), (5, 1), (2, 0)]).map(|o| o.0), Some(poor), "bare columns change nothing");
    assert_eq!(offer(&[(2, 1), (6, 1), (8, 1)]).map(|o| o.0), Some(poor), "richer cells out of the band are not offered");
    assert_eq!(offer(&[(6, 1), (8, 1)]), None, "nothing in the band");
    assert_eq!(offer(&[(4, 1), (3, 1)]).map(|o| o.0), Some(tie_a), "a tie goes to the smaller cell");
    assert_eq!(offer(&[(3, 1), (4, 1)]).map(|o| o.0), Some(tie_a), "whatever the column order");
    assert_eq!(offer(&[(2, 1), (3, 1)]).map(|o| o.0), Some(tie_a), "the richer cell wins");
    assert_eq!(crate::body::mouth_field_offer(&fv, &view, &[(2, 1)], h, &body, Diet::only(Food::Litter)), None);

    // Defend the richer cells: one nibble raises their defence to 0.9.
    for s in [tie_a, tie_b] {
        assert!(flora.take_field_foliage(s, TURF, 1e-9, &band).is_some());
    }
    let fv = flora.view();
    assert!(close(defence(&fv, tie_a), 0.9), "fixture: defence {}", defence(&fv, tie_a));
    let offer = |cols: &[(i64, u32)]| crate::body::mouth_field_offer(&fv, &view, cols, h, &body, diet);
    let e_def = edible_by_hand(&fv, tie_a, TURF);
    assert!(0.1 * e_def < e_poor, "fixture: the defended cell must offer less than the poor one");
    let got = offer(&[(3, 1)]).expect("a defended cell still offers");
    assert!(close(got.2, e_def) && close(got.3, 0.1 * e_def), "defended: {got:?}, by hand edible {e_def}");
    assert_eq!(offer(&[(3, 1), (2, 1)]).map(|o| o.0), Some(poor), "the defended cell loses to the poorer one");
}

/// **Habitat reach agrees with the live mouth** (plan §4, habitat founding and reach): on a
/// seeded stepped terrain, for each of several field cells taken alone, the faces
/// [`RouteMap::faces_reaching_field`] lists are exactly the faces whose live mouth
/// (`mouth_field_offer` over that face's mouth columns from its own height) is offered the
/// cell. Some faces cover the cell's column and are still refused by the band, and some
/// reach it.
///
/// Catches: reach that skips the band test (founding plans food a body cannot bite); a
/// band read from the wrong face height; reach answering for a cell no mouth column covers.
///
/// [`RouteMap::faces_reaching_field`]: crate::encounter::RouteMap::faces_reaching_field
#[test]
fn habitat_reach_of_a_field_cell_is_the_faces_whose_live_mouth_takes_it() {
    let (phys, body) = browser();
    let mut rng = 0x5eed_u64;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let heights: Vec<u32> = (0..12 * 3).map(|_| 1 + (next() % 4) as u32).collect();
    let world = terrain(12, 3, |x, z| heights[(z * 12 + x) as usize]);
    let view = world.view();
    let map = crate::encounter::RouteMap::for_founder(&view, &phys);
    let diet = Diet::only(Food::Foliage);
    let (mut reached, mut refused_by_band) = (0, 0);
    for (x, z) in [(1u32, 0u32), (4, 1), (5, 2), (7, 1), (10, 0), (11, 2)] {
        let mut flora = Flora::new(flora_config(true, 0.0));
        let wood = flora.config().species(TURF).wood_max;
        let site = seed(&mut flora, &world, x, z, TURF, wood);
        let fv = flora.view();
        let cell = fv.field.cell_at(site).expect("the cell").clone();
        let mut reach = map.faces_reaching_field(&fv, &view, &cell, diet);
        reach.sort_unstable();
        let mut live: Vec<usize> = Vec::new();
        for (i, face) in map.faces.iter().enumerate() {
            let cols = map.mouth_columns(i);
            if crate::body::mouth_field_offer(&fv, &view, &cols, face.y, &body, diet).is_some() {
                live.push(i);
            } else if cols.contains(&(i64::from(x), z)) {
                refused_by_band += 1;
            }
        }
        assert_eq!(reach, live, "cell {site:?}: reach against the live mouth");
        reached += live.len();
    }
    assert!(reached > 0, "no face reached any cell: vacuous");
    assert!(refused_by_band > 0, "no face over a cell's column was refused by its band: the band was never tested");
}

// ------------------------------------------------------------------ occupancy and live grid

/// A seeded world for the live grid: rolling ground with two ledges, woody stands, field
/// cells of all three covers (some stripped to their floors), litter, and browsers.
fn landscape(seed_: u64, field: bool) -> (World, Flora, Fauna) {
    let (w, d) = (24u32, 6u32);
    let mut s = seed_;
    let mut rnd = move |n: u64| {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 33) % n
    };
    let heights: Vec<u32> = (0..w * d).map(|_| 1 + rnd(4) as u32).collect();
    let mut world = terrain(w, d, |x, z| heights[(z * w + x) as usize]);
    for _ in 0..2 {
        let (x, z) = (rnd(u64::from(w - 1)) as i64, rnd(u64::from(d)) as u32);
        for dx in 0..2 {
            world.apply(WorldCommand::SetMaterial { x: x + dx, y: 9, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(flora_config(field, 0.25));
    let mut covered = Vec::new();
    for k in 0..30 {
        let (x, z) = (rnd(u64::from(w)) as u32, rnd(u64::from(d)) as u32);
        let sp = [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion, Plant::Bloomcrown, Plant::Umbrellafrond][k % 5];
        let wood = (0.3 + 0.7 * rnd(1000) as f64 / 1000.0) * flora.config().species(sp).wood_max;
        if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species: sp, wood }) && k % 5 < 3 {
            covered.push((x, z));
        }
    }
    let field_sites: Vec<Site> = flora.view().field.cells().iter().map(|c| c.site).collect();
    for site in field_sites.iter().step_by(3) {
        let sp = flora.view().field.cell_at(*site).expect("cell").stocks[0].species;
        let _ = flora.take_field_foliage(*site, sp, 1e9, &(0..=i64::from(H)));
    }
    for i in 0..6u32 {
        let (x, z) = (rnd(u64::from(w)) as u32, rnd(u64::from(d)) as u32);
        let y = heights[(z * w + x) as usize];
        // SIGHT-PUSH: litter worth 0.1, 0.6 and 1.4 voxels of pile.
        let fc = cubarium_voxel_flora::FloraConfig::default();
        let organic = [0.1, 0.6, 1.4][i as usize % 3] * V * V * V * fc.litter_bulk_density_kg_m3 / fc.litter_kg_per_unit;
        flora.deposit(
            Site { x, y, z },
            cubarium_voxel_flora::Deposit {
                kind: cubarium_voxel_flora::DepositKind::Litter,
                organic,
                mineral: 0.02 * organic,
                energy: 2.0 * organic,
            },
        );
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    for k in 0..6 {
        let (x, z) = covered.get(k).copied().unwrap_or((rnd(u64::from(w)) as u32, rnd(u64::from(d)) as u32));
        fauna.apply(
            &world,
            Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: k as f64 },
        );
    }
    (world, flora, fauna)
}

/// **A field cell shows in the occupancy by its class: foliage while above its floors,
/// stripped at them, nothing once cleared** (plan §3.6), read off a fresh build in the row
/// over the support of a cell no stand reaches.
fn env_at(world: &World, flora: &Flora, fauna: &Fauna, site: Site) -> Option<Fine> {
    let v = world.view();
    let occ = senses::build_occupancy(&v, &flora.view(), &fauna.view(), true, None);
    occ.environment(v.config.index(i64::from(site.x), site.y + 1, site.z))
}

/// **The live grid patched with the field on reads as a fresh build** (plan §3.6: the cone
/// grid follows the field through its dirty list, not by rebuilding). Through bites that
/// strip a field cell and that only nibble one, a cover founded and a cell cleared, and six
/// plant steps, every cell, pool top, body and ray reads as the one-pass build, at one
/// thread and three ([`crate::cone_speed_tests::assert_live_is_fresh`]). A lone bite that
/// strips a cell is a patch re-laying exactly one column (no rebuild); a nibble that
/// crosses no level re-lays none. A cell under no stand shows foliage, then stripped, then
/// nothing.
///
/// Catches: a bite that changes a cell's class without dirtying it (the live grid keeps
/// the stale class); dirtying the whole neighbourhood or rebuilding on every field change
/// (the churn the dirty list is for); the patch laying field cells before the stands
/// (a stand's claim lost).
#[test]
fn the_live_grid_with_the_field_on_reads_as_a_fresh_build() {
    for (seed_, threads) in [(5u64, 1usize), (23, 3)] {
        let (mut world, mut flora, fauna) = landscape(seed_, true);
        // One plant step first: the field's showing is synced (before the first sync a
        // bite lists its cell whether or not its showing moved, a re-lay of one column).
        flora.step_with(&mut world, threads);
        let n_field = flora.view().field.cells().len();
        assert!(n_field >= 6, "fixture: only {n_field} field cells");
        let mut live = senses::LiveGrid::default();
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);

        // A field cell with edible stock that no stand's disc reaches: its row is its own.
        let lone = {
            let fv = flora.view();
            fv.field
                .cells()
                .iter()
                .find(|c| {
                    fv.field.edible_at(fv.config, c.site) > 0.0
                        && fv.stands_near(i64::from(c.site.x), c.site.z, 24, 6).is_some_and(|s| s.len() == 0)
                })
                .map(|c| (c.site, c.stocks[0].species))
                .expect("fixture: a field cell with edible stock clear of every stand")
        };
        let (site, sp) = lone;
        assert_eq!(env_at(&world, &flora, &fauna, site), Some(Fine::FoliageCrown), "a cell above its floors shows foliage");
        let all = 0..=i64::from(H);
        // A nibble that leaves it above its floors: no re-lay.
        let e = flora.view().field.edible_at(flora.config(), site);
        let (r0, p0, l0) = (live.rebuilds, live.patches, live.relaid);
        assert!(flora.take_field_foliage(site, sp, 0.2 * e, &all).is_some());
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        assert_eq!((live.rebuilds, live.patches - p0, live.relaid - l0), (r0, 1, 0), "a nibble: {live:?}");
        // Strip it: one patch, one column.
        let (r0, p0, l0) = (live.rebuilds, live.patches, live.relaid);
        assert!(flora.take_field_foliage(site, sp, 1e9, &all).is_some());
        assert_eq!(env_at(&world, &flora, &fauna, site), Some(Fine::StrippedCrown), "a cell at its floors shows stripped");
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        assert_eq!((live.rebuilds, live.patches - p0, live.relaid - l0), (r0, 1, 1), "a strip: {live:?}");
        // Cleared: nothing.
        assert!(flora.apply(&world, FloraCommand::Clear { x: i64::from(site.x), z: site.z }));
        assert_eq!(env_at(&world, &flora, &fauna, site), None, "a cleared cell shows nothing");
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        // A cover founded on a bare column.
        let bare = (0..24u32)
            .flat_map(|x| (0..6u32).map(move |z| (x, z)))
            .find(|&(x, z)| {
                let fv = flora.view();
                fv.field.column(x).all(|c| c.site.z != z)
                    && fv.stands.iter().all(|s| (s.site.x, s.site.z) != (x, z))
            })
            .expect("a bare column");
        let wood = flora.config().species(Plant::Velvetpad).wood_max;
        seed(&mut flora, &world, bare.0, bare.1, Plant::Velvetpad, wood);
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        // Plant steps: the stripped cells regrow past their floors.
        for _ in 0..6 {
            flora.step_with(&mut world, threads);
            crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        }
        assert!(live.patches > live.rebuilds, "seed {seed_}: the patch path hardly ran ({live:?})");
    }
}

// ------------------------------------------------------------------ the feeding cone

/// **The feeding cone reads a field cell's edible stock against its threshold, and a stand
/// on the same cell is read first** (plan §3.6). Flat ground; a mat alone on one face, and
/// a mat sharing another face with a woody seedling whose one foliage layer sits in the
/// mat's row. With the threshold half the lone mat's edible stock the cone sees foliage
/// there; at twice it, stripped. The seedling's layer holds less than the threshold while
/// the mat under it holds more: the cone sees the stand's stripped class, not the mat's.
///
/// Catches: the field read with the defence or the band instead of the cell's whole edible
/// stock; the field consulted before a stand claiming the cell; a field cell's class
/// decided by the eye's base class alone.
#[test]
fn the_feeding_cone_reads_a_field_cell_against_its_threshold_after_any_stand() {
    let h = 3u32;
    let world = terrain(10, 3, |_, _| h);
    let view = world.view();
    let mut flora = Flora::new(flora_config(true, 0.0));
    let wmax = flora.config().species(TURF).wood_max;
    let lone = seed(&mut flora, &world, 2, 1, TURF, wmax);
    let shared = seed(&mut flora, &world, 6, 1, TURF, wmax);
    // A woody seedling on the mat's face (the field is not a stand: the face takes it).
    let tiny = 2.0 * flora.config().species(Plant::Bloomcrown).alive_min;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 6, z: 1, species: Plant::Bloomcrown, wood: tiny }));
    let e_mat = edible_by_hand(&flora.view(), shared, TURF);
    {
        let fv = flora.view();
        let st = fv.stands.iter().find(|s| s.site == shared).expect("the seedling on the mat's face");
        let e_st = fv.layers(st).find(|l| l.cell == i64::from(h) + 1).map(|l| l.edible()).expect("fixture: a layer in the mat's row");
        assert!(e_st > 0.1 * e_mat, "fixture: the seedling holds {e_st}");
    }
    // Leave the seedling a tenth of the mat's stock above its floor.
    let take = {
        let fv = flora.view();
        let st = fv.stands.iter().find(|s| s.site == shared).expect("seedling");
        fv.layers(st).map(|l| l.edible()).sum::<f64>() - 0.1 * e_mat
    };
    assert!(flora.take_foliage(shared, take).is_some());
    let fauna = Fauna::new(FaunaConfig::default());
    let fv = flora.view();
    let e_st = {
        let st = fv.stands.iter().find(|s| s.site == shared).expect("seedling");
        fv.layers(st).filter(|l| l.cell == i64::from(h) + 1).map(|l| l.edible()).sum::<f64>()
    };
    let e_lone = edible_by_hand(&fv, lone, TURF);
    assert!(e_st > 0.0 && e_st < 0.5 * e_mat, "fixture: seedling {e_st}, mat {e_mat}");
    let occ = senses::build_occupancy(&view, &fv, &fauna.view(), true, None);
    let cell = |s: Site| view.config.index(i64::from(s.x), h + 1, s.z);
    assert_eq!(occ.environment(cell(lone)), Some(Fine::FoliageCrown), "the eye's base class of the lone mat");
    assert_eq!(occ.environment(cell(shared)), Some(Fine::FoliageCrown), "the eye's base class of the shared face");
    let phys = FaunaConfig::default().founder(Founder::Browser).clone();
    let emit = FaunaConfig::default().cue.emit_reference;
    let reference = phys.taste_reference_on(emit, V, fv.config);
    assert!(reference > 0.0 && reference.is_finite());
    // The gate whose threshold `reference · g / (1 − g)` is `t`.
    let cone_at = |t: f64, s: Site| {
        let gate = t / (reference + t);
        senses::FeedingCone::new(&view, &fv, &occ, &phys, gate, emit).environment(cell(s))
    };
    assert_eq!(cone_at(0.5 * e_lone, lone), Some(Fine::FoliageCrown), "a mat over the threshold");
    assert_eq!(cone_at(2.0 * e_lone, lone), Some(Fine::StrippedCrown), "a mat under the threshold");
    assert_eq!(cone_at(0.5 * e_mat, shared), Some(Fine::StrippedCrown), "the stand on the cell is read first");
}

// ------------------------------------------------------------------ the switch off

/// **With the switch off the field is never read and costs the live grid nothing** (plan
/// §7: default off, today's path). A cover seeded is a stand and the field stays empty;
/// a field bite refuses and books nothing; no mouth is offered field; and the live grid
/// held across a copied flora (another field log) patches rather than rebuilding.
///
/// Catches: an empty field whose fresh log on every clone forces a full rebuild each stage
/// (the churn the switch off must not pay); a field path reachable with the switch off.
#[test]
fn with_the_switch_off_the_field_is_never_read_and_never_rebuilds_the_grid() {
    let (mut world, flora, fauna) = landscape(9, false);
    assert!(flora.view().field.is_empty(), "the field stays empty with the switch off");
    assert!(
        flora.view().stands.iter().any(|s| s.species == TURF || s.species == Plant::Velvetpad || s.species == Plant::Stonecushion),
        "the covers came up as stands"
    );
    let mut flora = flora;
    let site = flora.view().stands[0].site;
    let ledger = flora.view().ledger.clone();
    assert!(flora.take_field_foliage(site, TURF, 1e9, &(0..=i64::from(H))).is_none());
    assert_eq!(*flora.view().ledger, ledger, "a refused field bite booked something");
    let (_, body) = browser();
    let view = world.view();
    let cols: Vec<(i64, u32)> = (0..24).flat_map(|x| (0..6).map(move |z| (x, z))).collect();
    for y in 0..6 {
        assert!(crate::body::mouth_field_offer(&flora.view(), &view, &cols, y, &body, Diet::ANY).is_none());
    }
    let mut live = senses::LiveGrid::default();
    crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, 1);
    let copy = flora.clone();
    crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &copy, &fauna, 1);
    assert_eq!((live.rebuilds, live.patches), (1, 1), "a copied flora rebuilt the live grid: {live:?}");
    let mut flora = copy;
    for _ in 0..3 {
        flora.step_with(&mut world, 1);
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, 1);
    }
}
