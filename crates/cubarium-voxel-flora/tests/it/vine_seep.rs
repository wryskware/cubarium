//! **VINE-SEEP**, the rock-seep drinker (`flora.latticevine.seep_drinker`;
//! `design/groundcover-field-plan-2026-10-18.md` §6.3 V3, decided in §8 D9): independent
//! tests written from the rule, not from the implementation's output.
//!
//! The rule under test: each covered face also drinks the pore water of the solid cell it
//! clings to. A face's demand is `transpiration · leafiness · max(μ_root, μ_wall)`, split
//! root box : wall cell as `μ_root : μ_wall`, each μ the vine's ramp on its own material's
//! available-water scale. Face wants join the drink's per-voxel split (each voxel gives at
//! most its water above wilting, shared by demand). Dormancy reads the mean over the
//! vine's faces of `max(root, min(wall, 1))`. Off, or on with every wall dry, the drink is
//! the old one.
//!
//! Every world is hand-built and tiny: bedrock at `y = 0`, soil at `y = 1..=2`, a one
//! voxel thick rock wall at `x = 6`, `y = 1..=TOP`, 0.25 m voxels. The wall's west faces
//! front `x = 5` (foot `(5, 2)`), its east faces front `x = 7` (foot `(7, 2)`). Water is
//! written on each material's own available-water scale (0 at its wilting point, 1 at its
//! field capacity). The plant layer is stepped alone (the world's water never moves), so
//! every change in a store is the drink's. Expected values are hand-derived from the rule;
//! every vine number a test leans on is set here, so retuning the defaults changes none.

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{
    DT, Face, FaceDir, Flora, FloraConfig, Site, VineConfig, VineId, VineSeed,
};

const TOP: u32 = 12;

// ------------------------------------------------------------------ fixtures

/// Pore fraction that puts material `m` at available water `a` on its own scale.
fn pore_for(m: Material, a: f64) -> f64 {
    let mats = Materials::DEFAULT;
    let (wp, fc) = (mats.wilting_point(m), mats.field_capacity(m));
    wp + a * (fc - wp)
}

/// Rock's available water at saturation (pore 1).
fn rock_saturated_avail() -> f64 {
    let mats = Materials::DEFAULT;
    let (wp, fc) = (
        mats.wilting_point(Material::Rock),
        mats.field_capacity(Material::Rock),
    );
    (1.0 - wp) / (fc - wp)
}

/// The world: soil (pore fraction `soil_pore`) at `y = 1..=2` everywhere except the wall
/// column; the wall's rock rows holding `wall_pore(y)`; and, with `head_m`, an aquifer whose
/// table saturates the permeable rows under it (one table step at build; the plant layer
/// is stepped alone after, so the zone holds still).
fn build(soil_pore: f64, wall_pore: &dyn Fn(u32) -> f64, head_m: Option<f64>) -> World {
    build_with(soil_pore, wall_pore, head_m, &[])
}

/// [`build`] with `edits` (cell, material) laid over the plan last, holding no water.
fn build_with(
    soil_pore: f64,
    wall_pore: &dyn Fn(u32) -> f64,
    head_m: Option<f64>,
    edits: &[((i64, u32), Material)],
) -> World {
    let mut cells: BTreeMap<(i64, u32, u32), (Material, f64)> = BTreeMap::new();
    for x in 0..13i64 {
        for y in 1..=2 {
            cells.insert((x, y, 0), (Material::Soil, soil_pore));
        }
    }
    for y in 1..=TOP {
        cells.insert((6, y, 0), (Material::Rock, wall_pore(y)));
    }
    for &((x, y), m) in edits {
        cells.insert((x, y, 0), (m, 0.0));
    }
    let mut w = World::empty(VoxelConfig {
        width: 13,
        height: TOP + 4,
        depth: 1,
        voxel_m: 0.25,
        seed: 7,
        rain_m_per_s: 0.0,
        initial_aquifer_head_m: head_m.unwrap_or(0.0),
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let vol = w.config().voxel_volume();
    for (&(x, y, z), &(m, pore)) in &cells {
        let want = pore * Materials::DEFAULT.pore_capacity(m) * vol;
        if want > 0.0 {
            let got = w.apply(WorldCommand::AddWater {
                x,
                y,
                z,
                volume_m3: want,
            });
            assert!(
                (got - want).abs() < 1e-15,
                "fixture: the void took {got} of {want}"
            );
        }
        w.apply(WorldCommand::SetMaterial {
            x,
            y,
            z,
            material: m,
        });
    }
    if head_m.is_some() {
        cubarium_voxel::water::water_table(&mut w, 1);
    }
    // The fixture is what it says: every unsaturated cell reads the pore it was given.
    let v = w.view();
    for (&(x, y, z), &(_, pore)) in &cells {
        let got = v.pore_at(x, y, z);
        if got < 1.0 {
            assert!(
                (got - pore).abs() < 1e-9,
                "fixture: ({x},{y},{z}) reads {got}, not {pore}"
            );
        }
    }
    w
}

/// The west face of the wall at height `y`.
fn west(y: u32) -> Face {
    Face::new(6, y, 0, FaceDir::NegX)
}

/// The east face of the wall at height `y`.
fn east(y: u32) -> Face {
    Face::new(6, y, 0, FaceDir::PosX)
}

/// No spreading, no sisters, no economy: the cover stays the faces a test built, at the
/// leafiness it built them. Litter never decomposes. The ramps: wilt 0.1, full 0.5; dry
/// below 0.2, wet above 0.5.
fn frozen(seep: bool, transpiration: f64) -> FloraConfig {
    let mut c = FloraConfig {
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        ..FloraConfig::default()
    };
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: transpiration,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        dry_spell_s: 0.5,
        wet_spell_s: 1.0,
        leaf_fall_s: 1e9,
        assimilation: 0.0,
        leaf_upkeep: 0.0,
        wood_upkeep: 0.0,
        regrow_rate: 0.0,
        spread_cost: 1e12,
        spread_check_s: DT,
        sister_cost: 1e12,
        contest_threshold: 0.3,
        contest_check_s: DT,
        spur_reserve_min: 1e12,
        seep_drinker: seep,
        ..VineConfig::default()
    };
    c
}

/// [`frozen`] with the economy running (income, upkeep, regrowth, spurs): for the
/// old-path equality, where income must depend on the water met.
fn live(seep: bool) -> FloraConfig {
    let mut c = frozen(seep, 1e-9);
    let v = &mut c.latticevine;
    v.assimilation = 20.0;
    v.leaf_upkeep = 0.01;
    v.wood_upkeep = 0.001;
    v.regrow_rate = 1.0;
    v.leaf_fall_s = 0.5;
    v.spur_share = 1.0;
    v.spur_reserve_min = 0.1;
    v.bud_s = 0.5;
    v.flower_s = 0.5;
    v.fruit_s = 0.5;
    v.spent_s = 0.5;
    c
}

/// A vine rooted at `root` covering `faces`; `faces[0]` is its founding face (leafiness 1,
/// the seed's), the rest at `leaf`.
fn vine(flora: &mut Flora, world: &World, root: Site, faces: &[Face], leaf: f64) -> VineId {
    let id = flora
        .seed_vine(
            world,
            VineSeed {
                root,
                first: faces[0],
                reserve: 5.0,
                lineage: None,
            },
        )
        .unwrap_or_else(|| panic!("fixture: founder at {root:?} on {:?} refused", faces[0]));
    for &f in &faces[1..] {
        assert!(
            flora.cover_face(world, id, f, leaf),
            "fixture: cover_face refused {f:?}"
        );
    }
    id
}

fn west_foot() -> Site {
    Site { x: 5, y: 2, z: 0 }
}

fn east_foot() -> Site {
    Site { x: 7, y: 2, z: 0 }
}

fn the_vine(flora: &Flora, id: VineId) -> cubarium_voxel_flora::Vine {
    *flora
        .view()
        .cover
        .vine(id)
        .unwrap_or_else(|| panic!("vine {id} is gone"))
}

/// Pore water (m³) in the wall column's rows `y`, summed.
fn wall_m3(w: &World, rows: impl Iterator<Item = u32>) -> f64 {
    rows.map(|y| w.view().pore_water_m3(6, y, 0)).sum()
}

/// Pore water (m³) in every soil cell.
fn soil_m3(w: &World) -> f64 {
    let v = w.view();
    let mut s = 0.0;
    for x in 0..13i64 {
        if x == 6 {
            continue;
        }
        for y in 1..=2 {
            s += v.pore_water_m3(x, y, 0);
        }
    }
    s
}

/// One rock cell's water above its wilting point at pore `p`, m³.
fn rock_drinkable(w: &World, p: f64) -> f64 {
    let mats = Materials::DEFAULT;
    (p - mats.wilting_point(Material::Rock)).max(0.0)
        * mats.pore_capacity(Material::Rock)
        * w.config().voxel_volume()
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-300)
}

fn session(flora: &Flora) -> (f64, f64) {
    flora.view().cover.session_drink_m3()
}

// ------------------------------------------------------------------ 1. conservation

/// **Water conserves through face draws**: over a few steps of a wet foot and a wet wall,
/// the world's `transpiration_out`, the flora's `transpired_m3`, the vines' session root +
/// seep and the stores' drop all agree; the wall gave exactly the seep and the soil
/// exactly the root draw.
#[test]
fn face_draws_conserve_water_and_each_counter_matches_its_store() {
    let mut world = build(
        pore_for(Material::Soil, 1.0),
        &|_| pore_for(Material::Rock, 1.0),
        None,
    );
    let mut flora = Flora::new(frozen(true, 1e-7));
    let faces: Vec<Face> = (3..=TOP).map(west).collect();
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);

    let (w0, s0) = (wall_m3(&world, 1..=TOP), soil_m3(&world));
    let (t0, f0) = (
        world.view().ledger.transpiration_out,
        flora.view().ledger.transpired_m3,
    );
    let stored0 = world.view().stored_m3();
    let mut drank = 0.0;
    for _ in 0..5 {
        flora.step(&mut world);
        drank += the_vine(&flora, id).drank_m3;
    }
    let (root, seep) = session(&flora);
    let world_t = world.view().ledger.transpiration_out - t0;
    let flora_t = flora.view().ledger.transpired_m3 - f0;
    let wall_gave = w0 - wall_m3(&world, 1..=TOP);
    let soil_gave = s0 - soil_m3(&world);

    assert!(
        seep > 0.0,
        "a wet wall under a leafy face must feed it (seep {seep})"
    );
    assert!(root > 0.0, "the root box stays a source (root {root})");
    assert!(
        close(world_t, flora_t, 1e-12),
        "world transpired {world_t:e}, flora {flora_t:e}"
    );
    assert!(
        close(root + seep, flora_t, 1e-9),
        "session root+seep {:e} vs transpired {flora_t:e}",
        root + seep
    );
    assert!(
        close(drank, flora_t, 1e-9),
        "Σ drank_m3 {drank:e} vs transpired {flora_t:e}"
    );
    assert!(
        close(wall_gave, seep, 1e-9),
        "the wall gave {wall_gave:e}, seep booked {seep:e}"
    );
    assert!(
        close(soil_gave, root, 1e-9),
        "the soil gave {soil_gave:e}, root booked {root:e}"
    );
    let stored_drop = stored0 - world.view().stored_m3();
    assert!(
        close(stored_drop, world_t, 1e-9),
        "stores fell {stored_drop:e}, transpired {world_t:e}"
    );
    assert!(
        world.view().total_residual().abs() < 1e-12,
        "world residual {}",
        world.view().total_residual()
    );
}

/// **A saturated row under the water table draws from the aquifer**: faces on wall rows
/// inside the saturated zone (and a root box inside it too) take their water out of the
/// aquifer; the rows still read full; the aquifer's drop is the whole drink, and the books
/// agree.
#[test]
fn saturated_wall_rows_draw_from_the_aquifer_and_the_books_agree() {
    // Head 1.2 m on 0.25 m voxels: rows 0..=4 have centres under it. The west foot column
    // is bedrock, so the air the faces front stands on impermeable ground and takes no
    // seepage (standing water would unseat the faces); the root box's soil is x = 4.
    let mut world = build_with(
        pore_for(Material::Soil, 0.0),
        &|_| 0.0,
        Some(1.2),
        &[((5, 1), Material::Bedrock), ((5, 2), Material::Bedrock)],
    );
    assert_eq!(
        world.view().pore_at(4, 2, 0),
        1.0,
        "fixture: the root box is under the table"
    );
    assert_eq!(
        world.view().free_at(5, 3, 0),
        0.0,
        "fixture: no seepage in front of the faces"
    );
    for y in 1..=4 {
        assert_eq!(
            world.view().pore_at(6, y, 0),
            1.0,
            "fixture: wall row {y} under the table"
        );
    }
    assert!(
        world.view().pore_at(6, 5, 0) < 1.0,
        "fixture: wall row 5 above the table"
    );
    let mut flora = Flora::new(frozen(true, 1e-6));
    let id = vine(&mut flora, &world, west_foot(), &[west(3), west(4)], 1.0);
    let aq0 = world.view().aquifer_m3;
    let (t0, f0) = (
        world.view().ledger.transpiration_out,
        flora.view().ledger.transpired_m3,
    );
    for _ in 0..5 {
        flora.step(&mut world);
    }
    let (root, seep) = session(&flora);
    let world_t = world.view().ledger.transpiration_out - t0;
    let flora_t = flora.view().ledger.transpired_m3 - f0;
    let aq_gave = aq0 - world.view().aquifer_m3;
    assert!(
        seep > 0.0,
        "a saturated wall must feed the faces on it (seep {seep})"
    );
    assert!(
        close(world_t, flora_t, 1e-12),
        "world {world_t:e} vs flora {flora_t:e}"
    );
    assert!(
        close(root + seep, flora_t, 1e-9),
        "session {:e} vs transpired {flora_t:e}",
        root + seep
    );
    assert!(
        close(aq_gave, flora_t, 1e-9),
        "every drawn cell is saturated: the aquifer gave {aq_gave:e} of {flora_t:e}"
    );
    for y in 1..=4 {
        assert_eq!(
            world.view().pore_at(6, y, 0),
            1.0,
            "wall row {y} stays full by rule"
        );
    }
    assert!(!the_vine(&flora, id).dormant);
    assert!(
        world.view().total_residual().abs() < 1e-12,
        "world residual {}",
        world.view().total_residual()
    );
}

// ------------------------------------------------------------------ 2. dry walls give nothing

/// **A face on a wall at or below wilting draws nothing** (and neither does one whose wall
/// sits under the vine's own `wilt_water` on the available scale: μ is 0 there), while the
/// root still drinks.
#[test]
fn a_dry_wall_gives_nothing() {
    for (label, wall) in [
        ("bone dry", 0.0),
        ("at wilting", pore_for(Material::Rock, 0.0)),
        (
            "under the vine's wilt_water",
            pore_for(Material::Rock, 0.05),
        ),
    ] {
        let mut world = build(pore_for(Material::Soil, 1.0), &|_| wall, None);
        let mut flora = Flora::new(frozen(true, 1e-6));
        let faces: Vec<Face> = (3..=TOP).map(west).collect();
        vine(&mut flora, &world, west_foot(), &faces, 1.0);
        let w0 = wall_m3(&world, 1..=TOP);
        for _ in 0..5 {
            flora.step(&mut world);
        }
        let (root, seep) = session(&flora);
        assert_eq!(seep, 0.0, "{label}: the wall fed the faces {seep:e}");
        assert_eq!(wall_m3(&world, 1..=TOP), w0, "{label}: the wall lost water");
        assert!(root > 0.0, "{label}: the root box must still drink");
    }
}

// ------------------------------------------------------------------ 3. sharing a wall

/// **The split, by hand**: with ample water (no scarcity) every face's demand is met, so
/// `drank = transpiration · Σ leafiness · max(μ_root, μ_wall) · dt`, the wall's share is
/// `μ_wall / (μ_root + μ_wall)` of it and the root's the rest. Two cases: μ_root = μ_wall =
/// 1 (half and half), and μ_wall = ½ (rock at available 0.3, ramp 0.1 → 0.5) with μ_root
/// = 1 (a third from the wall, the face still at full demand).
#[test]
fn a_face_demand_is_split_root_to_wall_by_their_ramps() {
    for (wall_avail, mu_wall) in [(1.0, 1.0), (0.3, 0.5)] {
        let mut world = build(
            pore_for(Material::Soil, 1.0),
            &|_| pore_for(Material::Rock, wall_avail),
            None,
        );
        let trans = 1e-8;
        let mut flora = Flora::new(frozen(true, trans));
        let faces: Vec<Face> = (3..=TOP).map(west).collect();
        let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);
        let leaf: f64 = flora
            .view()
            .cover
            .faces_of(id)
            .iter()
            .map(|c| c.leafiness)
            .sum();
        flora.step(&mut world);
        let (root, seep) = session(&flora);
        let mu_root = 1.0;
        let demand = trans * leaf * f64::max(mu_root, mu_wall) * DT;
        let want_seep = demand * mu_wall / (mu_root + mu_wall);
        assert!(
            close(root + seep, demand, 1e-9),
            "wall {wall_avail}: drank {:e}, demand {demand:e}",
            root + seep
        );
        assert!(
            close(seep, want_seep, 1e-9),
            "wall {wall_avail}: seep {seep:e}, rule {want_seep:e}"
        );
        assert!(
            close(root, demand - want_seep, 1e-9),
            "wall {wall_avail}: root {root:e}, rule {:e}",
            demand - want_seep
        );
        assert!(close(the_vine(&flora, id).drank_m3, demand, 1e-9));
    }
}

/// **Scarce wall water is shared by demand and never over-drawn**: two vines cover the two
/// sides of the same wall voxels (one at leafiness 1, the other at ½), on dry feet (no
/// root demand) and a barely wet wall, with a demand far past what the wall holds. Each
/// faced voxel gives exactly its water above wilting (and no more), the first vine gets
/// twice the second's, and no wall row — including rows that share a bucket with a faced
/// row — falls below the wilting point, so distinct rows of one bucket never take more
/// than the bucket.
#[test]
fn scarce_wall_water_is_shared_by_demand_and_never_below_wilting() {
    let p = pore_for(Material::Rock, 0.6);
    let mut world = build(pore_for(Material::Soil, 0.0), &|_| p, None);
    let mut flora = Flora::new(frozen(true, 10.0));
    let a_faces: Vec<Face> = (3..=TOP).map(west).collect();
    let b_faces: Vec<Face> = (3..=TOP).map(east).collect();
    let a = vine(&mut flora, &world, west_foot(), &a_faces, 1.0);
    let b = vine(&mut flora, &world, east_foot(), &b_faces, 0.5);
    // Each faced voxel's water above wilting `d`, split by the two faces' wants there
    // (leafiness · μ_wall, μ_wall equal on one voxel): vine a's expected take, by hand.
    let d = rock_drinkable(&world, p);
    let leaf_of = |f: Face| flora.view().cover.face(f).unwrap().leafiness;
    let want_a: f64 = (3..=TOP)
        .map(|y| {
            let (la, lb) = (leaf_of(west(y)), leaf_of(east(y)));
            d * la / (la + lb)
        })
        .sum();
    assert!(
        leaf_of(east(TOP)) == 0.5 && leaf_of(east(3)) == 1.0,
        "fixture: b's founder leafy, the rest ½"
    );
    let faced_rows = TOP - 2;
    let supply = faced_rows as f64 * rock_drinkable(&world, p);
    let w0 = wall_m3(&world, 1..=TOP);

    flora.step(&mut world);

    let (root, seep) = session(&flora);
    let wall_gave = w0 - wall_m3(&world, 1..=TOP);
    assert_eq!(root, 0.0, "dry feet: no root draw");
    assert!(
        close(wall_gave, supply, 1e-9),
        "each faced voxel gives its water above wilting: gave {wall_gave:e}, held {supply:e}"
    );
    assert!(
        close(seep, wall_gave, 1e-9),
        "seep {seep:e} vs the wall's drop {wall_gave:e}"
    );
    let wp = Materials::DEFAULT.wilting_point(Material::Rock);
    for y in 1..=TOP {
        let got = world.view().pore_at(6, y, 0);
        assert!(
            got >= wp - 1e-12,
            "wall row {y} drawn below wilting: {got} < {wp}"
        );
    }
    let (da, db) = (the_vine(&flora, a).drank_m3, the_vine(&flora, b).drank_m3);
    assert!(close(da + db, seep, 1e-9));
    assert!(
        close(da, want_a, 1e-9),
        "vine a took {da:e}; shared by demand it is {want_a:e}"
    );
    assert!(
        close(db, supply - want_a, 1e-9),
        "vine b took {db:e}; shared by demand it is {:e}",
        supply - want_a
    );
}

// ------------------------------------------------------------------ 4. dormancy

/// Step until `id` is dormant (true) or `n` ticks pass (false).
fn goes_dormant(flora: &mut Flora, world: &mut World, id: VineId, n: usize) -> bool {
    for _ in 0..n {
        flora.step(world);
        if the_vine(flora, id).dormant {
            return true;
        }
    }
    false
}

/// **Dormancy follows the face-mean water**: a wet cliff over a dry foot keeps the vine
/// awake with the switch on (and the same vine goes dormant with it off, so the fixture
/// does dry the root); a dry wall over a dry foot goes dormant.
#[test]
fn a_wet_cliff_keeps_a_dry_footed_vine_awake_and_a_dry_wall_does_not() {
    let dry_soil = pore_for(Material::Soil, 0.0);
    let span = (5.0 / DT).round() as usize; // ten dry spells
    let faces: Vec<Face> = (3..=TOP).map(west).collect();

    let mut world = build(dry_soil, &|_| pore_for(Material::Rock, 1.0), None);
    let mut flora = Flora::new(frozen(true, 1e-9));
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);
    assert!(
        !goes_dormant(&mut flora, &mut world, id, span),
        "a wet cliff over a dry foot went dormant"
    );
    assert!(
        the_vine(&flora, id).water > 0.5,
        "face-mean water {}",
        the_vine(&flora, id).water
    );

    let mut world = build(dry_soil, &|_| pore_for(Material::Rock, 1.0), None);
    let mut flora = Flora::new(frozen(false, 1e-9));
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);
    assert!(
        goes_dormant(&mut flora, &mut world, id, span),
        "control: switch off, a dry foot must go dormant"
    );

    let mut world = build(dry_soil, &|_| 0.0, None);
    let mut flora = Flora::new(frozen(true, 1e-9));
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);
    assert!(
        goes_dormant(&mut flora, &mut world, id, span),
        "a dry wall over a dry foot stayed awake"
    );
}

/// **A few saturated faces don't keep a mostly dry cover awake**: one face of ten on a
/// saturated wall cell (available ≈ 2.7 on rock's scale), nine on dry rock, a dry foot.
/// The mean of `min(wall, 1)` is 0.1, under `dry_water` 0.2, so the vine goes dormant; the
/// unclamped mean would be ≈ 0.27 and keep it awake.
#[test]
fn a_few_saturated_faces_do_not_keep_a_dry_cover_awake() {
    let sat = rock_saturated_avail();
    assert!(
        sat / 10.0 > 0.2,
        "fixture: the unclamped mean must clear dry_water"
    );
    // The wall's top row is its run's top layer, a bucket of its own: saturate it alone.
    let mut world = build(
        pore_for(Material::Soil, 0.0),
        &|y| if y == TOP { 1.0 } else { 0.0 },
        None,
    );
    assert_eq!(
        world.view().pore_at(6, TOP, 0),
        1.0,
        "fixture: the top wall cell is saturated"
    );
    assert_eq!(
        world.view().pore_at(6, TOP - 1, 0),
        0.0,
        "fixture: the row under it is dry"
    );
    let mut flora = Flora::new(frozen(true, 1e-9));
    let faces: Vec<Face> = (3..=TOP).map(west).collect();
    assert_eq!(faces.len(), 10);
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);
    flora.step(&mut world);
    let water = the_vine(&flora, id).water;
    assert!(
        close(water, 0.1, 1e-6),
        "face-mean water {water}: one of ten faces at min(sat, 1) = 1"
    );
    let span = (5.0 / DT).round() as usize;
    assert!(
        goes_dormant(&mut flora, &mut world, id, span),
        "one saturated face of ten kept the cover awake"
    );
}

// ------------------------------------------------------------------ 5. the old path

/// The comparable state of a run: per vine (water, drank, reserve, dormant), per face
/// (leafiness, nectar, fruit), and the world's pore water and transpiration.
fn state(
    flora: &Flora,
    world: &World,
) -> (
    Vec<(f64, f64, f64, bool)>,
    Vec<(Face, f64, f64, f64)>,
    Vec<f64>,
    f64,
) {
    let v = flora.view();
    let vines = v
        .cover
        .vines()
        .iter()
        .map(|x| (x.water, x.drank_m3, x.reserve, x.dormant))
        .collect();
    let mut faces: Vec<(Face, f64, f64, f64)> = v
        .cover
        .faces()
        .into_iter()
        .map(|c| (c.face, c.leafiness, c.nectar, c.fruit))
        .collect();
    faces.sort_by_key(|f| f.0);
    let wv = world.view();
    let mut pores = Vec::new();
    for x in 0..13i64 {
        for y in 0..wv.config.height {
            pores.push(wv.pore_water_m3(x, y, 0));
        }
    }
    (vines, faces, pores, wv.ledger.transpiration_out)
}

/// **Switch off, or on with every wall dry, is today's path**: the same vines with the
/// economy running (income limited by the water met, spurs, regrowth) on a wet foot,
/// stepped 60 ticks, end in the same state whichever way. Two vines, one with a half-leafy
/// cover, so the per-face sum and the per-vine sum have different terms. Compared to a
/// rounding, not to the bit.
#[test]
fn switch_on_with_dry_walls_matches_switch_off() {
    let run = |seep: bool, wall: f64| {
        // Root available 0.3: μ_root = ½, so the water met limits income.
        let mut world = build(pore_for(Material::Soil, 0.3), &|_| wall, None);
        let mut flora = Flora::new(live(seep));
        let a: Vec<Face> = (3..=TOP).map(west).collect();
        let b: Vec<Face> = (3..=8).map(east).collect();
        vine(&mut flora, &world, west_foot(), &a, 1.0);
        vine(&mut flora, &world, east_foot(), &b, 0.5);
        for _ in 0..60 {
            flora.step(&mut world);
        }
        state(&flora, &world)
    };
    for (label, wall) in [
        ("bone dry", 0.0),
        ("at wilting", pore_for(Material::Rock, 0.0)),
    ] {
        let off = run(false, wall);
        assert!(off.0.iter().any(|v| v.1 > 0.0), "fixture: the vines drink");
        let on = run(true, wall);
        assert_eq!(on.0.len(), off.0.len(), "{label}: vine count");
        for (k, (x, y)) in on.0.iter().zip(&off.0).enumerate() {
            assert!(
                close(x.0, y.0, 1e-9)
                    && close(x.1, y.1, 1e-9)
                    && close(x.2, y.2, 1e-9)
                    && x.3 == y.3,
                "{label}: vine {k} on {x:?} vs off {y:?}"
            );
        }
        assert_eq!(on.1.len(), off.1.len(), "{label}: face count");
        for (x, y) in on.1.iter().zip(&off.1) {
            assert!(
                x.0 == y.0
                    && close(x.1, y.1, 1e-9)
                    && close(x.2, y.2, 1e-9)
                    && close(x.3, y.3, 1e-9),
                "{label}: face on {x:?} vs off {y:?}"
            );
        }
        for (k, (x, y)) in on.2.iter().zip(&off.2).enumerate() {
            assert!(
                close(*x, *y, 1e-12) || (x - y).abs() < 1e-18,
                "{label}: pore water at {k}: {x:e} vs {y:e}"
            );
        }
        assert!(
            close(on.3, off.3, 1e-9),
            "{label}: transpired {:e} vs {:e}",
            on.3,
            off.3
        );
    }
}

// ------------------------------------------------------------------ 6. the planned drink

/// **The overlapped drink equals the chained one** on an untouched world, wall draws
/// included (scarce water in a multi-row bucket, where a bound read row by row against a
/// falling fill would short later rows).
#[test]
fn a_planned_drink_on_an_untouched_world_takes_what_the_chained_drink_takes() {
    let p = pore_for(Material::Rock, 0.6);
    let make = || {
        let world = build(pore_for(Material::Soil, 1.0), &|_| p, None);
        let mut flora = Flora::new(frozen(true, 10.0));
        let faces: Vec<Face> = (3..=TOP).map(west).collect();
        vine(&mut flora, &world, west_foot(), &faces, 1.0);
        (world, flora)
    };
    let (mut chained_w, mut chained_f) = make();
    chained_f.step(&mut chained_w);
    let (mut planned_w, mut planned_f) = make();
    let copy = planned_w.clone();
    planned_f.step_planned(&copy, 1);
    planned_f.settle_drink(&mut planned_w);

    let (cr, cs) = session(&chained_f);
    let (pr, ps) = session(&planned_f);
    assert!(cs > 0.0 && cr > 0.0);
    assert!(close(ps, cs, 1e-9), "planned seep {ps:e} vs chained {cs:e}");
    assert!(close(pr, cr, 1e-9), "planned root {pr:e} vs chained {cr:e}");
    let (cw, pw) = (wall_m3(&chained_w, 1..=TOP), wall_m3(&planned_w, 1..=TOP));
    assert!(
        close(cw, pw, 1e-9),
        "wall left: chained {cw:e}, planned {pw:e}"
    );
    assert!(close(
        chained_f.view().ledger.transpired_m3,
        planned_f.view().ledger.transpired_m3,
        1e-9
    ));
}

/// **A planned drink's shortfall comes off the counter that asked**: the drink is planned
/// off a copy, then the live world loses the top wall cell's water and a root-box cell's
/// before the settle. The seep counter ends at what the wall actually gave, the root
/// counter at what the soil gave, `drank_m3` at their sum, and the two transpiration
/// books at the same number.
#[test]
fn a_planned_shortfall_is_debited_from_the_seep_and_root_counters_that_asked() {
    let mut world = build(
        pore_for(Material::Soil, 1.0),
        &|_| pore_for(Material::Rock, 1.0),
        None,
    );
    let mut flora = Flora::new(frozen(true, 1e-6));
    let faces: Vec<Face> = (3..=TOP).map(west).collect();
    let id = vine(&mut flora, &world, west_foot(), &faces, 1.0);

    let copy = world.clone();
    flora.step_planned(&copy, 1);
    let (plan_root, plan_seep) = session(&flora);
    assert!(
        plan_root > 0.0 && plan_seep > 0.0,
        "fixture: the plan draws from both"
    );

    // Between the plan and the settle the live world loses the top wall cell (its own
    // bucket) and the foot's soil cell to something else.
    for (x, y) in [(6i64, TOP), (5, 2)] {
        world.apply(WorldCommand::WithdrawPore {
            x,
            y,
            z: 0,
            volume_m3: 1.0,
        });
        assert_eq!(
            world.view().pore_at(x, y, 0),
            0.0,
            "fixture: ({x},{y}) drained"
        );
    }
    let (w0, s0) = (wall_m3(&world, 1..=TOP), soil_m3(&world));
    let (t0, f0) = (
        world.view().ledger.transpiration_out,
        flora.view().ledger.transpired_m3,
    );

    flora.settle_drink(&mut world);

    let wall_gave = w0 - wall_m3(&world, 1..=TOP);
    let soil_gave = s0 - soil_m3(&world);
    let (root, seep) = session(&flora);
    assert!(
        seep < plan_seep && root < plan_root,
        "fixture: both sources fell short (seep {seep:e} of {plan_seep:e}, root {root:e} of {plan_root:e})"
    );
    assert!(
        close(seep, wall_gave, 1e-9),
        "seep {seep:e}, the wall gave {wall_gave:e}"
    );
    assert!(
        close(root, soil_gave, 1e-9),
        "root {root:e}, the soil gave {soil_gave:e}"
    );
    let drank = the_vine(&flora, id).drank_m3;
    assert!(
        close(drank, wall_gave + soil_gave, 1e-9),
        "drank_m3 {drank:e} vs given {:e}",
        wall_gave + soil_gave
    );
    let world_t = world.view().ledger.transpiration_out - t0;
    let flora_t = flora.view().ledger.transpired_m3 - f0;
    // The world's book already holds the fixture's drains (≈ 10⁴ × this drink), so its
    // difference carries that base's rounding: compared to 1e-9, not to the bit.
    assert!(
        close(world_t, flora_t, 1e-9),
        "world {world_t:e} vs flora {flora_t:e}"
    );
    assert!(close(flora_t, root + seep, 1e-9));
}

/// ROCK-FOUNDING (Wrysk, 2026-10-19: "found rock drier first, then switch it on"): the
/// seep drinker is on in a default flora. A decided switch, not a tuned number.
#[test]
fn the_seep_drinker_is_on_by_default() {
    assert!(FloraConfig::default().latticevine.seep_drinker);
    assert!(VineConfig::default().seep_drinker);
}

// ------------------------------------------------------------------ 9. the cycle closes over many drinks

/// One unit in the last place of `x` (positive, finite `x`).
fn ulp(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1) - x
}

/// **SEEP-LEDGER**: the closed cycle stays closed to rounding over many drinks of many
/// sub-ulp wall draws, above and below the water table.
///
/// The world: the wall of [`build_with`], `DEPTH` voxels deep, under the closed budget;
/// the table at 1.2 m saturates its rows `1..=4`; the aquifer is then charged to 700 m³,
/// so one unit in its last place (`u`, 1.1e-13 m³) is far bigger than any one cell's draw.
/// A leafy vine covers the west faces of rows 3..=8 across the whole depth: rows 3 and 4
/// draw on the aquifer (64 voxels), rows 5..=8 on the rock's own buckets. With the root box
/// saturated too (μ_root = μ_wall = 1) each face sends half its demand,
/// `transpiration · DT / 2`, to its wall cell: set to `0.3 u`, under the half-ulp an
/// addition to the aquifer can register, while a drink's aquifer draws together come to
/// about `19 u`.
///
/// The law: `stored + atmosphere − (initial + user_in + …)` is the world's total residual,
/// and nothing here moves it but rounding. Booked once per drink, each store's rounding is
/// at most half an ulp of that store per drink (the aquifer's `u / 2` dominating), so over
/// `STEPS` drinks the residual moves by under `STEPS · u` (a 2× margin). Booked per cell,
/// every draw under `u / 2` vanishes from the aquifer while it is still added to
/// `transpiration_out`: the residual climbs by about `19 u` a drink.
#[test]
fn many_sub_ulp_wall_draws_keep_the_closed_cycle_closed() {
    const DEPTH: u32 = 16;
    const STEPS: usize = 200;
    let mut cells: BTreeMap<(i64, u32, u32), (Material, f64)> = BTreeMap::new();
    for z in 0..DEPTH {
        for x in 0..13i64 {
            for y in 1..=2 {
                let m = if x == 5 { Material::Bedrock } else { Material::Soil };
                cells.insert((x, y, z), (m, pore_for(Material::Soil, 1.0)));
            }
        }
        for y in 1..=TOP {
            cells.insert((6, y, z), (Material::Rock, pore_for(Material::Rock, 1.0)));
        }
    }
    let mut world = World::empty(VoxelConfig {
        width: 13,
        height: TOP + 4,
        depth: DEPTH,
        voxel_m: 0.25,
        seed: 7,
        rain_m_per_s: 0.0,
        closed_water_budget: true,
        initial_aquifer_head_m: 1.2,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let vol = world.config().voxel_volume();
    for (&(x, y, z), &(m, pore)) in &cells {
        let want = pore * Materials::DEFAULT.pore_capacity(m) * vol;
        if want > 0.0 {
            world.apply(WorldCommand::AddWater { x, y, z, volume_m3: want });
        }
        world.apply(WorldCommand::SetMaterial { x, y, z, material: m });
    }
    cubarium_voxel::water::water_table(&mut world, 1);
    let charge = 700.0 - world.view().aquifer_m3;
    world.apply(WorldCommand::ChargeAquifer { volume_m3: charge });
    let u = ulp(world.view().aquifer_m3);
    for z in 0..DEPTH {
        for y in 1..=4 {
            assert_eq!(world.view().pore_at(6, y, z), 1.0, "fixture: wall ({y},{z}) under the table");
        }
        assert!(world.view().pore_at(6, 5, z) < 1.0, "fixture: wall row 5 above the table");
        assert_eq!(world.view().pore_at(4, 2, z), 1.0, "fixture: the root box is saturated");
    }

    // Half of each face's demand goes to its wall: 0.3 u.
    let transpiration = 2.0 * 0.3 * u / DT;
    let mut flora = Flora::new(frozen(true, transpiration));
    let mut order = Vec::new();
    for y in [3, 4, 5, 6, 7, 8] {
        for z in 0..DEPTH {
            order.push(Face::new(6, y, z, FaceDir::NegX));
        }
    }
    let id = vine(&mut flora, &world, west_foot(), &order, 1.0);

    let r0 = world.view().total_residual();
    let aq0 = world.view().aquifer_m3;
    for _ in 0..STEPS {
        flora.step(&mut world);
    }
    let (_, seep) = session(&flora);
    assert!(!the_vine(&flora, id).dormant, "a wet cliff keeps the vine awake");
    assert!(
        seep > 0.25 * u * (STEPS * 4 * DEPTH as usize) as f64,
        "the faces drank from the wall (seep {seep:e}, u {u:e})"
    );
    assert!(aq0 - world.view().aquifer_m3 > 0.0, "the aquifer paid the saturated rows");
    let drift = world.view().total_residual() - r0;
    assert!(
        drift.abs() < STEPS as f64 * u,
        "the closed cycle drifted {drift:e} over {STEPS} drinks (bound {:e}, u {u:e})",
        STEPS as f64 * u
    );
}
