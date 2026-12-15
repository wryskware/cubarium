//! **The latticevine face cover**, written before the rule: the fifteen behaviour tests of
//! `design/handoffs/latticevine-cover-sim-2026-09-23.md`, against the API sketch in
//! `src/cover.rs`. The spec is D15 Revision 2
//! (`design/art-direction/species-dossier-D15-latticevine-2026-09-23.md`).
//!
//! Every world here is hand-built and small: a bedrock floor, soil at `y = 1..=2`, and rock
//! walls, ledges or overhangs placed by hand, on the 0.25 m reference voxel. Most tests
//! use a **wall at `x = 6`** whose west faces (`FaceDir::NegX`, front voxel at `x = 5`)
//! carry the cover, rooted at the **foot** `(5, 2, z)`.
//!
//! Soil water is written through the material's own `wilting_point` / `field_capacity`
//! (the package-F available-water scale), never as a pore literal. Rain is read the way
//! the model reads it, `VoxelView::is_raining`: two worlds with the same terrain and soil,
//! one open-budget world with a positive rain rate (raining) and one without, and the
//! plant layer — which borrows its world per call — stepped against whichever the test
//! needs. The same twin trick switches the root between wet and dry soil.
//!
//! Config helpers set every vine number a test depends on explicitly, so the implementer's
//! defaults change none of these results. `FloraView::organic`, `mineral` and `energy`
//! must count the vines: the residual checks here are the crate's own closure rule.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command, CoveredFace, DT, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, Vine,
    VineConfig, VineId, VineSeed, face_eligible, face_exposed, face_light, snapshot,
};

// ------------------------------------------------------------------ fixtures

/// A hand-built floor plan: dimensions and the solids laid over the soil floor, last write
/// wins. Built into a [`World`] as many times as a test needs twins.
#[derive(Clone)]
struct Plan {
    width: u32,
    height: u32,
    depth: u32,
    cells: BTreeMap<(i64, u32, u32), Material>,
    /// The world's `soil_hold_deg`. 0 (soil holds nowhere, every open face the vine's) unless
    /// a test sets it: these fixtures' walls are fins one voxel thick, whose foot and top
    /// read as gentle ground at the slope's radius of 3 (VINE-SLOPE), and the rules tested
    /// here other than the slope's are the vine's own. The slope's tests ([`Plan::held`])
    /// build walls of the ground.
    soil_hold_deg: f64,
}

impl Plan {
    /// Soil at `y = 1..=2` everywhere over the bedrock row.
    fn new(width: u32, height: u32, depth: u32) -> Plan {
        let mut p = Plan {
            width,
            height,
            depth,
            cells: BTreeMap::new(),
            soil_hold_deg: 0.0,
        };
        for x in 0..width as i64 {
            for z in 0..depth {
                for y in 1..=2 {
                    p.set(x, y, z, Material::Soil);
                }
            }
        }
        p
    }

    fn set(&mut self, x: i64, y: u32, z: u32, m: Material) {
        self.cells.insert((x, y, z), m);
    }

    /// The same plan with the soil's holding angle `deg`.
    fn held(mut self, deg: f64) -> Plan {
        self.soil_hold_deg = deg;
        self
    }

    /// A cliff of rock: `x` in `at..at + thick`, `y = 1..=top`, across every `z`; ground,
    /// not a fin.
    fn cliff(width: u32, height: u32, depth: u32, at: i64, thick: i64, top: u32) -> Plan {
        let mut p = Plan::new(width, height, depth);
        for x in at..at + thick {
            for z in 0..depth {
                for y in 1..=top {
                    p.set(x, y, z, Material::Rock);
                }
            }
        }
        p
    }

    /// A rock wall at `x = 6`, `y = 1..=top`, across every `z`.
    fn wall(width: u32, height: u32, depth: u32, top: u32) -> Plan {
        let mut p = Plan::new(width, height, depth);
        for z in 0..depth {
            for y in 1..=top {
                p.set(6, y, z, Material::Rock);
            }
        }
        p
    }

    /// The world: every soil voxel holding available water `avail` (0 = wilting point,
    /// 1 = field capacity); rock dry; raining every tick when `raining`.
    fn world(&self, avail: f64, raining: bool) -> World {
        let mut w = World::empty(VoxelConfig {
            width: self.width,
            height: self.height,
            depth: self.depth,
            voxel_m: 0.25,
            seed: 11,
            rain_m_per_s: if raining { 1e-6 } else { 0.0 },
            soil_hold_deg: self.soil_hold_deg,
            ..VoxelConfig::default()
        });
        let (wp, fc) = (
            cubarium_voxel::Materials::DEFAULT.wilting_point(Material::Soil),
            cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil),
        );
        let pore = wp + avail * (fc - wp);
        let cap = cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil)
            * w.config().voxel_volume();
        for (&(x, y, z), &m) in &self.cells {
            if m == Material::Soil && pore > 0.0 {
                let got = w.apply(WorldCommand::AddWater {
                    x,
                    y,
                    z,
                    volume_m3: pore * cap,
                });
                assert!(
                    (got - pore * cap).abs() < 1e-15,
                    "fixture: the void took {got}"
                );
            }
            w.apply(WorldCommand::SetMaterial {
                x,
                y,
                z,
                material: m,
            });
        }
        w
    }
}

/// The west face of the wall at height `y`, slab `z`.
fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

/// The wall's foot on slab `z`: the soil support face whose air voxel fronts `wf(3, z)`.
fn foot(z: u32) -> Site {
    Site { x: 5, y: 2, z }
}

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// Every vine number set explicitly: fast enough that a few hundred ticks show the rule,
/// litter never decomposes (so litter totals are exact), and nothing else in the layer
/// moves. Wet soil (available 1) is above `wet_water`; dry soil (available 0) is below
/// `dry_water`.
fn fast() -> FloraConfig {
    let mut c = FloraConfig {
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        ..FloraConfig::default()
    };
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: 1e-9,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        dry_spell_s: 0.5,
        wet_spell_s: 1.0,
        leaf_fall_s: 0.5,
        assimilation: 20.0,
        underside_light: 0.15,
        leaf_mass: 0.1,
        runner_mass: 0.05,
        leaf_upkeep: 0.01,
        wood_upkeep: 0.001,
        regrow_rate: 1.0,
        spread_cost: 0.2,
        spread_check_s: DT,
        sister_cost: 0.5,
        contest_threshold: 0.3,
        contest_check_s: DT,
        spur_reserve_min: 0.1,
        // Every face cycles back to back (no rest), a flower opening with 0.01 and a
        // bunch setting with 0.02 over the 2 s cycle.
        spur_share: 1.0,
        bud_s: 0.5,
        flower_s: 0.5,
        fruit_s: 0.5,
        spent_s: 0.5,
        nectar_per_face_s: 0.01 / 2.0,
        fruit_per_face_s: 0.02 / 2.0,
        energy_density: 1.0,
        ..VineConfig::default()
    };
    c
}

/// [`fast`] with the economy stopped: no income, no upkeep, no regrowth, and spread,
/// sisters and spurs unaffordable. Reserves stay exactly where a test put them, so a
/// comparison of reserve per face is exact across a step.
fn frozen() -> FloraConfig {
    let mut c = fast();
    let v = &mut c.latticevine;
    v.assimilation = 0.0;
    v.leaf_upkeep = 0.0;
    v.wood_upkeep = 0.0;
    v.regrow_rate = 0.0;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.spur_reserve_min = 1e12;
    c
}

/// [`fast`] with no spreading and no sisters: the cover stays the faces a test built.
fn fixed_cover() -> FloraConfig {
    let mut c = fast();
    c.latticevine.spread_cost = 1e12;
    c.latticevine.sister_cost = 1e12;
    c
}

fn seed(flora: &mut Flora, world: &World, root: Site, first: Face, reserve: f64) -> VineId {
    flora
        .seed_vine(
            world,
            VineSeed {
                root,
                first,
                reserve,
                lineage: None,
            },
        )
        .unwrap_or_else(|| panic!("fixture: founder at {root:?} on {first:?} refused"))
}

/// Hand-build `id`'s cover on the wall's west faces `ys`, slab `z`, at full leaf.
fn cover_column(
    flora: &mut Flora,
    world: &World,
    id: VineId,
    z: u32,
    ys: std::ops::RangeInclusive<u32>,
) {
    for y in ys {
        assert!(
            flora.cover_face(world, id, wf(y, z), 1.0),
            "fixture: cover_face refused {:?} for vine {id}",
            wf(y, z)
        );
    }
}

fn vine(flora: &Flora, id: VineId) -> Vine {
    *flora
        .view()
        .cover
        .vine(id)
        .unwrap_or_else(|| panic!("vine {id} is gone"))
}

fn face(flora: &Flora, f: Face) -> Option<CoveredFace> {
    flora.view().cover.face(f).copied()
}

fn owner(flora: &Flora, f: Face) -> Option<VineId> {
    face(flora, f).map(|c| c.owner)
}

/// Faces owned by any vine of `lineage`.
fn lineage_faces(flora: &Flora, lineage: u64) -> BTreeSet<Face> {
    let view = flora.view();
    view.cover
        .faces()
        .into_iter()
        .filter(|c| view.cover.vine(c.owner).map(|v| v.lineage) == Some(lineage))
        .map(|c| c.face)
        .collect()
}

fn total_litter(flora: &Flora) -> f64 {
    flora.view().ground.iter().map(|g| g.litter).sum()
}

fn litter_at(flora: &Flora, site: Site) -> f64 {
    flora.view().ground_at(site).map_or(0.0, |g| g.litter)
}

/// The crate's closure rule, with the vines in the totals.
fn assert_residuals(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, scale) in [
        (
            "organic",
            v.organic() - v.ledger.expected_organic(),
            v.organic(),
        ),
        (
            "mineral",
            v.mineral() - v.ledger.expected_mineral(),
            v.mineral(),
        ),
        (
            "energy",
            v.energy() - v.ledger.expected_energy(),
            v.energy(),
        ),
    ] {
        assert!(
            got.abs() <= 1e-9 * scale.abs().max(1.0),
            "{when}: flora {name} residual {got:e} (the vines must be in the totals and \
             every vine flow in the ledger)"
        );
    }
}

/// Step against the dry twin until `id` is dormant and every face it owns is leafless.
fn run_into_dormancy(flora: &mut Flora, dry: &mut World, id: VineId) {
    for _ in 0..200 {
        flora.step(dry);
        let v = vine(flora, id);
        let leafless = flora
            .view()
            .cover
            .faces_of(id)
            .into_iter()
            .all(|c| c.leafiness == 0.0);
        if v.dormant && leafless {
            return;
        }
    }
    panic!("a vine on dry soil never went dormant and leafless in 200 ticks (10 s)");
}

// ------------------------------------------------------------------ 1. climbing, no cap

/// A founder at a wall's foot covers its first face and, with water and light, climbs
/// the whole of a 94-face wall — far past any plausible size cap — stopping only at the
/// top. The same founder on dry soil (no income; its reserve buys a few faces at most)
/// does not get there: the climb is paid by income, not by the founder's purse.
#[test]
fn t01_a_founder_at_a_wall_foot_climbs_a_tall_wall_to_the_top_with_no_cap() {
    let top = 96;
    let plan = Plan::wall(12, 100, 1, top);
    let config = fast();
    let reserve = 3.0 * config.latticevine.spread_cost + 0.05;

    let climb = |avail: f64| -> (usize, bool) {
        let mut world = plan.world(avail, false);
        let mut flora = Flora::new(config.clone());
        let id = seed(&mut flora, &world, foot(0), wf(3, 0), reserve);
        let first = face(&flora, wf(3, 0)).expect("the founder covers its first face");
        assert_eq!(first.owner, id, "the first face is the founder's");
        assert!(first.rooted, "the first face carries the root");
        assert!(first.leafiness > 0.0, "a founder starts leafy");
        let lineage = vine(&flora, id).lineage;
        let mut reached = false;
        for _ in 0..400 {
            flora.step(&mut world);
            if lineage_faces(&flora, lineage).contains(&wf(top, 0)) {
                reached = true;
                break;
            }
        }
        assert_residuals(&flora, "after the climb");
        let covered = lineage_faces(&flora, lineage);
        if reached {
            for y in 3..=top {
                assert!(
                    covered.contains(&wf(y, 0)),
                    "the cover reached the top but skipped {:?}",
                    wf(y, 0)
                );
            }
        }
        (covered.len(), reached)
    };

    let (wet_faces, wet_reached) = climb(1.0);
    assert!(
        wet_reached,
        "a watered, lit vine must climb all {} faces of the wall within 400 ticks; it \
         covered {wet_faces} (a cap or a stall)",
        top - 2
    );
    let (dry_faces, dry_reached) = climb(0.0);
    assert!(
        !dry_reached && dry_faces < wet_faces,
        "without water the climb must stall: dry covered {dry_faces}, wet {wet_faces}"
    );
}

// ------------------------------------------------------------------ 2. hanging, undersides

/// A vine rooted on a ledge top covers the lip face below it, hangs down the cliff and
/// turns onto the overhang's underside. And an underside earns less than a side under the
/// same sky: [`face_light`] is the sky times 1 for a side and `underside_light` for an
/// underside.
///
/// ```text
///   y 10  R R R R R R R R S .      S = the soil ledge top, the root (8, 10)
///   y  6  R R R R R R R R R .      the cliff's +x face, y = 6..=10, fronts x = 9
///   y  5  R R R R R R . . . .      the recess: undersides (6..=8, 6, Down)
///   y  3  R R R R R R . . . .
///   y  1  soil floor
/// ```
#[test]
fn t02_a_ledge_top_vine_hangs_down_and_onto_the_underside_which_earns_less() {
    let mut plan = Plan::new(16, 16, 1);
    for x in 0..=8 {
        for y in 6..=10 {
            plan.set(x, y, 0, Material::Rock);
        }
    }
    for x in 0..=5 {
        for y in 3..=5 {
            plan.set(x, y, 0, Material::Rock);
        }
    }
    plan.set(8, 10, 0, Material::Soil);
    let mut world = plan.world(1.0, false);
    let config = fast();
    let mut flora = Flora::new(config.clone());
    let lip = Face::new(8, 10, 0, FaceDir::PosX);
    let id = seed(&mut flora, &world, Site { x: 8, y: 10, z: 0 }, lip, 5.0);
    assert!(
        face(&flora, lip).is_some_and(|c| c.owner == id && c.rooted),
        "a ledge-top founder covers the lip face below its root"
    );
    let lineage = vine(&flora, id).lineage;
    let underside = |f: &Face| f.dir == FaceDir::Down;
    for _ in 0..300 {
        flora.step(&mut world);
        if lineage_faces(&flora, lineage).iter().any(underside) {
            break;
        }
    }
    let covered = lineage_faces(&flora, lineage);
    for y in 6..=10 {
        let f = Face::new(8, y, 0, FaceDir::PosX);
        assert!(covered.contains(&f), "the vine must hang down to {f:?}");
    }
    assert!(
        covered.iter().any(underside),
        "the vine must turn onto the overhang's underside; it covers {covered:?}"
    );
    assert_residuals(&flora, "after hanging");

    let v = &config.latticevine;
    for sky in [0.1, 0.5, 1.0] {
        let side = face_light(v, FaceDir::PosX, sky);
        for dir in [FaceDir::NegX, FaceDir::PosZ, FaceDir::NegZ] {
            assert!(
                (face_light(v, dir, sky) - side).abs() < 1e-12,
                "all four sides see the same light at sky {sky}"
            );
        }
        assert!(
            (side - sky).abs() < 1e-12,
            "a side's factor is 1: {side} at {sky}"
        );
        let under = face_light(v, FaceDir::Down, sky);
        assert!(
            (under - sky * v.underside_light).abs() < 1e-12,
            "an underside's factor is underside_light: {under} at {sky}"
        );
        assert!(under < side, "an underside earns less under the same sky");
    }
}

// ------------------------------------------------------------------ 3. first come holds

/// Spread never takes a healthy owned face, a sister's or a stranger's. Three columns of
/// one wall: a young vine A in the middle, a stranger B and A's sister C (same lineage)
/// covering the outer two with deep reserves. All three race for the middle column's
/// free faces; at no tick does any face that was healthy (leafiness at or above the
/// contest threshold) before and after the tick change owner.
#[test]
fn t03_spread_never_takes_a_healthy_owned_face_sister_or_stranger() {
    let top = 12;
    let plan = Plan::wall(12, 16, 3, top);
    let mut world = plan.world(1.0, false);
    let config = fast();
    let threshold = config.latticevine.contest_threshold;
    let mut flora = Flora::new(config);
    let a = seed(&mut flora, &world, foot(1), wf(3, 1), 1.0);
    let lineage = vine(&flora, a).lineage;
    let b = seed(&mut flora, &world, foot(0), wf(3, 0), 1e3);
    cover_column(&mut flora, &world, b, 0, 4..=top);
    let c = flora
        .seed_vine(
            &world,
            VineSeed {
                root: foot(2),
                first: wf(3, 2),
                reserve: 1e3,
                lineage: Some(lineage),
            },
        )
        .expect("fixture: the sister founder");
    assert_eq!(
        vine(&flora, c).lineage,
        lineage,
        "a sister joins its lineage"
    );
    assert_ne!(vine(&flora, b).lineage, lineage, "a stranger does not");
    cover_column(&mut flora, &world, c, 2, 4..=top);

    let start = flora.view().cover.faces().len();
    let mut before: BTreeMap<Face, CoveredFace> = flora
        .view()
        .cover
        .faces()
        .into_iter()
        .map(|c| (c.face, c))
        .collect();
    for tick in 0..200 {
        flora.step(&mut world);
        let now: BTreeMap<Face, CoveredFace> = flora
            .view()
            .cover
            .faces()
            .into_iter()
            .map(|c| (c.face, c))
            .collect();
        for (f, was) in &before {
            if let Some(is) = now.get(f)
                && was.leafiness >= threshold
                && is.leafiness >= threshold
            {
                assert_eq!(
                    is.owner, was.owner,
                    "tick {tick}: healthy face {f:?} changed owner {} -> {}",
                    was.owner, is.owner
                );
            }
        }
        before = now;
    }
    assert!(
        flora.view().cover.faces().len() > start,
        "the fixture must actually spread onto the middle column"
    );
    assert_residuals(&flora, "after the race");
}

// ------------------------------------------------------------------ 4. contest

/// A face cropped below the contest threshold goes to the adjacent owner with more reserve
/// per covered face; its owner keeps it when ahead **or tied**. Two vines of three faces on
/// neighbouring columns, the economy frozen so reserves are exactly what the arm set.
#[test]
fn t04_a_weak_face_goes_to_the_neighbour_with_more_reserve_per_face_owner_keeps_ties() {
    let plan = Plan::wall(12, 10, 2, 5);
    for (arm, reserve_a, reserve_b, b_wins) in [
        ("challenger ahead", 0.3, 3.0, true),
        ("owner ahead", 3.0, 0.3, false),
        ("tied", 1.5, 1.5, false),
    ] {
        let mut world = plan.world(1.0, false);
        let mut flora = Flora::new(frozen());
        let a = seed(&mut flora, &world, foot(0), wf(3, 0), reserve_a);
        cover_column(&mut flora, &world, a, 0, 4..=5);
        let b = seed(&mut flora, &world, foot(1), wf(3, 1), reserve_b);
        cover_column(&mut flora, &world, b, 1, 4..=5);
        assert_eq!(flora.view().cover.faces_of(a).len(), 3, "{arm}: fixture");
        assert_eq!(flora.view().cover.faces_of(b).len(), 3, "{arm}: fixture");

        let weak = wf(4, 0);
        assert!(flora.crop(weak, 1e9).is_some(), "{arm}: crop the face bare");
        for _ in 0..3 {
            flora.step(&mut world);
        }
        let expect = if b_wins { b } else { a };
        assert_eq!(
            owner(&flora, weak),
            Some(expect),
            "{arm}: A {reserve_a}/3 per face against B {reserve_b}/3 — the weak face \
             belongs to {}",
            if b_wins { "B" } else { "A" }
        );
        let (na, nb) = if b_wins { (2, 4) } else { (3, 3) };
        assert_eq!(flora.view().cover.faces_of(a).len(), na, "{arm}: A's faces");
        assert_eq!(flora.view().cover.faces_of(b).len(), nb, "{arm}: B's faces");
        assert_residuals(&flora, arm);
    }
}

// ------------------------------------------------------------------ 5. sisters

/// Cover reaching a free soil ledge roots a sister there with the parent's lineage. The
/// faces nearer the sister's root along the cover switch to it; the rest stay. Afterwards
/// the two keep separate stocks: a bite from the sister moves the sister's reserve and
/// leaves the parent's exactly where an unbitten twin has it.
///
/// ```text
///   y 7   . L R      L = soil ledge (5, 7); its west face and underside carry cover
///   y 6   . . R      the wall's west faces y = 3..=6, root at the foot (5, 2)
///   y 3   . . R
///   y 2   S S R      path from the foot: 3, 4, 5, 6, ledge underside, ledge west face
///        x=4 5 6
/// ```
#[test]
fn t05_cover_reaching_free_soil_roots_a_sister_that_takes_the_nearer_faces() {
    let mut plan = Plan::wall(12, 16, 1, 10);
    plan.set(5, 7, 0, Material::Soil);
    let mut world = plan.world(1.0, false);
    let mut config = fixed_cover();
    config.latticevine.sister_cost = 0.5;
    let mut flora = Flora::new(config.clone());
    let parent = seed(&mut flora, &world, foot(0), wf(3, 0), 5.0);
    cover_column(&mut flora, &world, parent, 0, 4..=6);
    let ledge_under = Face::new(5, 7, 0, FaceDir::Down);
    let ledge_west = Face::new(5, 7, 0, FaceDir::NegX);
    assert!(
        flora.cover_face(&world, parent, ledge_under, 1.0),
        "fixture: the ledge's underside is cover-adjacent to (6, 6) by the concave corner"
    );
    assert!(
        flora.cover_face(&world, parent, ledge_west, 1.0),
        "fixture: the ledge's west face is cover-adjacent to its underside by the edge"
    );
    let ledge = Site { x: 5, y: 7, z: 0 };
    let lineage = vine(&flora, parent).lineage;

    let mut sister = None;
    for _ in 0..200 {
        flora.step(&mut world);
        sister = flora
            .view()
            .cover
            .vines()
            .iter()
            .find(|v| v.id != parent)
            .copied();
        if sister.is_some() {
            break;
        }
    }
    let sister = sister.expect("cover on a free soil ledge must root a sister within 200 ticks");
    assert_eq!(sister.root, ledge, "the sister roots on the ledge");
    assert_eq!(
        sister.lineage, lineage,
        "a sister shares the parent's lineage"
    );
    assert_eq!(
        flora.view().cover.vines().len(),
        2,
        "one sister, one parent"
    );
    for f in [ledge_west, ledge_under, wf(6, 0)] {
        assert_eq!(
            owner(&flora, f),
            Some(sister.id),
            "{f:?} is nearer the ledge root along the cover: the sister's"
        );
    }
    for f in [wf(3, 0), wf(4, 0), wf(5, 0)] {
        assert_eq!(
            owner(&flora, f),
            Some(parent),
            "{f:?} is nearer the foot along the cover: the parent's"
        );
    }
    assert!(
        face(&flora, ledge_west).unwrap().rooted,
        "the sister's root face"
    );
    assert!(
        face(&flora, wf(3, 0)).unwrap().rooted,
        "the parent's root face"
    );
    assert_residuals(&flora, "after the sister rooted");

    // Independence: one twin untouched, one with the sister bitten (kept above the
    // contest threshold, so no face changes hands).
    let (mut plain, mut plain_world) = (flora.clone(), world.clone());
    let (mut bitten, mut bitten_world) = (flora, world);
    let bite = 0.2 * config.latticevine.leaf_mass;
    assert!(
        bitten.crop(wf(6, 0), bite).is_some(),
        "the sister's face gives a bite"
    );
    for _ in 0..20 {
        plain.step(&mut plain_world);
        bitten.step(&mut bitten_world);
    }
    let (p0, p1) = (vine(&plain, parent), vine(&bitten, parent));
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-12);
    assert!(
        close(p0.reserve, p1.reserve) && close(p0.water, p1.water),
        "the parent's stocks must not feel a bite on its sister: reserve {} vs {}, water \
         {} vs {}",
        p0.reserve,
        p1.reserve,
        p0.water,
        p1.water
    );
    let (s0, s1) = (vine(&plain, sister.id), vine(&bitten, sister.id));
    assert!(
        !close(s0.reserve, s1.reserve),
        "the bitten sister's own reserve must move: {} vs {}",
        s0.reserve,
        s1.reserve
    );
}

// ------------------------------------------------------------------ 6. drought

/// A sustained dry spell brings dormancy, and not before it has lasted `dry_spell_s`. The
/// leaves fall to 0 and their whole mass lands as litter on the ground below the faces;
/// the runners stay, every face keeps its owner.
#[test]
fn t06_a_sustained_dry_spell_brings_dormancy_and_the_leaves_become_litter() {
    let plan = Plan::wall(12, 14, 1, 10);
    let mut dry = plan.world(0.0, false);
    let config = fixed_cover();
    let leaf_mass = config.latticevine.leaf_mass;
    let spell = ticks(config.latticevine.dry_spell_s);
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &dry, foot(0), wf(3, 0), 100.0);
    cover_column(&mut flora, &dry, id, 0, 4..=6);
    let leaf: f64 = flora
        .view()
        .cover
        .faces_of(id)
        .into_iter()
        .map(|c| c.leafiness * leaf_mass)
        .sum();
    assert!(leaf > 0.0, "fixture: four leafy faces");

    for _ in 0..spell / 2 {
        flora.step(&mut dry);
    }
    assert!(
        !vine(&flora, id).dormant,
        "half a dry spell is not a sustained one"
    );
    run_into_dormancy(&mut flora, &mut dry, id);

    let faces = flora.view().cover.faces_of(id);
    assert_eq!(
        faces.iter().map(|c| c.face).collect::<Vec<_>>(),
        vec![wf(3, 0), wf(4, 0), wf(5, 0), wf(6, 0)],
        "the runners stay: every face keeps its owner"
    );
    let litter = litter_at(&flora, foot(0));
    assert!(
        (litter - leaf).abs() <= 1e-9 * leaf,
        "the fallen leaf mass {leaf} must lie as litter at the foot, found {litter}"
    );
    assert!(
        (total_litter(&flora) - leaf).abs() <= 1e-9 * leaf,
        "and nowhere else"
    );
    assert_residuals(&flora, "dormant");
}

// ------------------------------------------------------------------ 7. hysteresis

/// One short wet pulse during dormancy regreens nothing. A sustained wet spell does, from
/// the root outward: no face greens before the face nearer the root has, and the outermost
/// greens strictly after the rooted one.
#[test]
fn t07_a_short_wet_pulse_does_not_regreen_a_sustained_spell_regreens_root_first() {
    let plan = Plan::wall(12, 14, 1, 10);
    let mut dry = plan.world(0.0, false);
    let mut wet = plan.world(1.0, false);
    let config = fixed_cover();
    let wet_spell = ticks(config.latticevine.wet_spell_s);
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &dry, foot(0), wf(3, 0), 100.0);
    cover_column(&mut flora, &dry, id, 0, 4..=8);
    run_into_dormancy(&mut flora, &mut dry, id);

    let assert_bare = |flora: &Flora, when: &str| {
        assert!(vine(flora, id).dormant, "{when}: still dormant");
        for c in flora.view().cover.faces_of(id) {
            assert_eq!(c.leafiness, 0.0, "{when}: {:?} regreened", c.face);
        }
    };
    for t in 0..wet_spell / 2 {
        flora.step(&mut wet);
        assert_bare(&flora, &format!("wet pulse tick {t}"));
    }
    for t in 0..wet_spell / 2 {
        flora.step(&mut dry);
        assert_bare(&flora, &format!("dry again tick {t}"));
    }

    let mut first_green: BTreeMap<u32, usize> = BTreeMap::new();
    for t in 0..300 {
        flora.step(&mut wet);
        for c in flora.view().cover.faces_of(id) {
            if c.leafiness > 0.0 {
                first_green.entry(c.face.y).or_insert(t);
            }
        }
        if first_green.len() == 6 {
            break;
        }
    }
    assert_eq!(
        first_green.len(),
        6,
        "a sustained wet spell regreens every face; greened: {first_green:?}"
    );
    assert!(!vine(&flora, id).dormant, "and ends dormancy");
    let order: Vec<usize> = (3..=8).map(|y| first_green[&y]).collect();
    assert!(
        order.windows(2).all(|w| w[0] <= w[1]),
        "regreening runs from the root outward: first-green ticks by height {order:?}"
    );
    assert!(
        order[5] > order[0],
        "the outermost face greens after the rooted one, not all at once: {order:?}"
    );
    assert_residuals(&flora, "regreened");
}

// ------------------------------------------------------------------ 8. starving

/// A dormant vine that cannot pay its woody upkeep loses its **outermost** faces first:
/// at every tick the faces it still owns are an unbroken run from its root, the first
/// loss comes only once it is dormant, and a lost face is unowned. The colony shrinks back
/// toward its root — some tick holds part of it — rather than vanishing whole.
#[test]
fn t08_a_starving_dormant_vine_loses_its_outermost_faces_first() {
    let plan = Plan::wall(12, 14, 1, 10);
    let mut dry = plan.world(0.0, false);
    let mut config = frozen();
    config.latticevine.wood_upkeep = 0.1;
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &dry, foot(0), wf(3, 0), 1.0);
    cover_column(&mut flora, &dry, id, 0, 4..=8);

    let mut lost = 0;
    let mut held = 6;
    let mut saw_partial = false;
    for t in 0..400 {
        flora.step(&mut dry);
        let alive = flora.view().cover.vine(id).copied();
        let ys: Vec<u32> = flora
            .view()
            .cover
            .faces_of(id)
            .into_iter()
            .map(|c| c.face.y)
            .collect();
        let expect: Vec<u32> = (3..3 + ys.len() as u32).collect();
        assert_eq!(
            ys, expect,
            "tick {t}: the faces held must run unbroken from the root, outermost lost first"
        );
        if ys.len() < held {
            if let Some(v) = alive {
                assert!(v.dormant, "tick {t}: a face was lost before dormancy");
            }
            for y in 3 + ys.len() as u32..3 + held as u32 {
                assert_eq!(
                    owner(&flora, wf(y, 0)),
                    None,
                    "tick {t}: a lost face is unowned"
                );
            }
            lost += held - ys.len();
            held = ys.len();
        }
        saw_partial |= (1..6).contains(&ys.len());
    }
    assert!(
        lost >= 2,
        "a starving dormant vine must lose faces; lost {lost}"
    );
    assert!(
        saw_partial,
        "the cover must shrink toward the root, holding part of itself at some tick"
    );
    assert_residuals(&flora, "starved");
}

// ------------------------------------------------------------------ 9. spurs

/// The first tick each of the vine's faces left `Bare`, over `n` ticks.
fn spur_starts(
    flora: &mut Flora,
    world: &mut World,
    id: VineId,
    n: usize,
) -> BTreeMap<Face, usize> {
    let mut starts = BTreeMap::new();
    for t in 0..n {
        flora.step(world);
        for c in flora.view().cover.faces_of(id) {
            if c.spur != SpurPhase::Bare {
                starts.entry(c.face).or_insert(t);
            }
        }
    }
    starts
}

/// Spurs cycle with reserve, rain or no rain, each face on its own clock (scattered
/// ticks), and never while dormant. Three arms on the same eight-face vine, with a rest
/// between cycles (`spur_share` 0.1 on the 2 s cycle: a 10 s mean cycle). Plants-flowering
/// -vines 2026-10-03 replaced the shower start.
#[test]
fn t09_spurs_cycle_on_their_own_clocks_with_reserve_scattered_and_never_dormant() {
    let plan = Plan::wall(12, 16, 1, 12);
    let resting = |mut c: FloraConfig| {
        c.latticevine.spur_share = 0.1;
        // Every face its own flower: this is the per-face clock (POLLINATION's blooms, which
        // start their faces together, are `tests/vine_bloom.rs`).
        c.latticevine.faces_per_bloom = 0.0;
        c
    };
    let build = |config: FloraConfig, avail: f64| {
        let sky = plan.world(avail, false);
        let mut flora = Flora::new(config);
        let id = seed(&mut flora, &sky, foot(0), wf(3, 0), 100.0);
        cover_column(&mut flora, &sky, id, 0, 4..=10);
        (flora, id, sky)
    };

    // No rain, reserve in hand: every spur starts within a minute, and not on one tick.
    let (mut flora, id, mut sky) = build(resting(fixed_cover()), 1.0);
    let starts = spur_starts(&mut flora, &mut sky, id, ticks(60.0));
    assert_eq!(starts.len(), 8, "every face's spur cycles, no shower needed: {starts:?}");
    let distinct: BTreeSet<usize> = starts.values().copied().collect();
    assert!(
        distinct.len() >= 6,
        "each face starts on its own clock, not together: {starts:?}"
    );

    // Without the reserve: nothing starts.
    let mut poor = resting(fixed_cover());
    poor.latticevine.spur_reserve_min = 1e12;
    let (mut flora, id, mut sky) = build(poor, 1.0);
    let starts = spur_starts(&mut flora, &mut sky, id, ticks(60.0));
    assert!(starts.is_empty(), "no reserve, no cycle: {starts:?}");

    // Dormant: nothing starts.
    let (mut flora, id, mut sky) = build(resting(fixed_cover()), 0.0);
    run_into_dormancy(&mut flora, &mut sky, id);
    let starts = spur_starts(&mut flora, &mut sky, id, ticks(60.0));
    assert!(
        starts.is_empty(),
        "a dormant vine's spurs do not cycle: {starts:?}"
    );
}

// ------------------------------------------------------------------ 10. nectar and fruit

/// Nectar exists only on faces in flower, fruit only on faces in fruit. `take_nectar` and
/// `take_fruit` deplete them to nothing and book exactly what they hand over as consumed.
/// Fruit nobody eats falls to litter when the spur goes spent.
#[test]
fn t10_nectar_only_in_flower_fruit_only_in_fruit_both_depletable_uneaten_fruit_to_litter() {
    let plan = Plan::wall(12, 16, 1, 12);
    let mut sky = plan.world(1.0, false);
    let mut rain = plan.world(1.0, true);
    let mut config = fixed_cover();
    config.latticevine.flower_s = 1.0;
    config.latticevine.fruit_s = 1.0;
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &sky, foot(0), wf(3, 0), 100.0);
    cover_column(&mut flora, &sky, id, 0, 4..=10);
    assert!(
        flora.take_nectar(wf(3, 0), 1.0).is_none(),
        "a bare spur has no nectar"
    );
    assert!(
        flora.take_fruit(wf(3, 0), 1.0).is_none(),
        "a bare spur has no fruit"
    );
    flora.step(&mut rain);

    // Drain one stock through `take` in two bites and check the books.
    fn drain(
        flora: &mut Flora,
        f: Face,
        stock: fn(&CoveredFace) -> f64,
        take: fn(&mut Flora, Face, f64) -> Option<cubarium_voxel_flora::Taken>,
        what: &str,
    ) {
        let have = stock(&face(flora, f).unwrap());
        let out0 = flora.view().ledger.consumed_organic_out;
        let first = take(flora, f, 0.5 * have).unwrap_or_else(|| panic!("{what}: a first bite"));
        assert!(
            first.organic > 0.0 && first.organic <= 0.5 * have + 1e-15,
            "{what}: the bite is bounded by the ask: {} of {have}",
            first.organic
        );
        let left = stock(&face(flora, f).unwrap());
        assert!(
            (left - (have - first.organic)).abs() <= 1e-12,
            "{what}: the stock drops by the bite: {left}"
        );
        let second = take(flora, f, 1e9).unwrap_or_else(|| panic!("{what}: the rest"));
        assert!(
            (second.organic - left).abs() <= 1e-12,
            "{what}: a greedy bite takes what is left, no more"
        );
        assert_eq!(stock(&face(flora, f).unwrap()), 0.0, "{what}: depleted");
        assert!(
            take(flora, f, 1e9).is_none(),
            "{what}: nothing after depletion"
        );
        let booked = flora.view().ledger.consumed_organic_out - out0;
        assert!(
            (booked - (first.organic + second.organic)).abs() <= 1e-12,
            "{what}: the ledger books exactly what was taken: {booked}"
        );
    }

    let (mut ate_nectar, mut ate_fruit, mut fell) = (false, false, false);
    for t in 0..300 {
        let before: BTreeMap<Face, CoveredFace> = flora
            .view()
            .cover
            .faces_of(id)
            .into_iter()
            .map(|c| (c.face, c))
            .collect();
        let litter0 = total_litter(&flora);
        flora.step(&mut sky);
        let now = flora.view().cover.faces_of(id);
        let mut dropped = 0.0;
        for c in &now {
            assert!(
                c.nectar >= 0.0 && c.fruit >= 0.0,
                "tick {t}: negative stock"
            );
            assert!(
                c.nectar == 0.0 || c.spur == SpurPhase::Flower,
                "tick {t}: {:?} holds nectar {} in {:?}",
                c.face,
                c.nectar,
                c.spur
            );
            assert!(
                c.fruit == 0.0 || c.spur == SpurPhase::Fruit,
                "tick {t}: {:?} holds fruit {} in {:?}",
                c.face,
                c.fruit,
                c.spur
            );
            let was = before[&c.face];
            if was.spur == SpurPhase::Fruit && c.spur == SpurPhase::Spent && was.fruit > 0.0 {
                dropped += was.fruit;
                fell = true;
            }
        }
        assert!(
            total_litter(&flora) - litter0 >= dropped - 1e-12,
            "tick {t}: uneaten fruit {dropped} must fall to litter"
        );
        if !ate_nectar
            && let Some(c) = now
                .iter()
                .find(|c| c.spur == SpurPhase::Flower && c.nectar > 0.0)
        {
            assert!(
                flora.take_fruit(c.face, 1.0).is_none(),
                "a flower has no fruit"
            );
            drain(
                &mut flora,
                c.face,
                |c| c.nectar,
                Flora::take_nectar,
                "nectar",
            );
            ate_nectar = true;
        }
        if !ate_fruit
            && let Some(c) = now
                .iter()
                .find(|c| c.spur == SpurPhase::Fruit && c.fruit > 0.0)
        {
            assert!(
                flora.take_nectar(c.face, 1.0).is_none(),
                "a fruit has no nectar"
            );
            drain(&mut flora, c.face, |c| c.fruit, Flora::take_fruit, "fruit");
            ate_fruit = true;
        }
        if ate_nectar && ate_fruit && fell {
            break;
        }
    }
    assert!(
        ate_nectar,
        "some face must flower with nectar after a shower"
    );
    assert!(ate_fruit, "some face must fruit with beads after a shower");
    assert!(fell, "some uneaten fruit must reach spent and fall");
    assert_residuals(&flora, "after feeding");
}

// ------------------------------------------------------------------ 11. shared water

/// A vine and a stand rooted on the same site both drink, through one split: with the
/// vine thirsty enough to empty the root box on its own, the stand still gets a share —
/// and less than it gets alone. The world's water is conserved: the pore water lost is
/// exactly what the two drank, the core's transpiration ledger and the flora's agree, and
/// the core's residual stays zero.
#[test]
fn t11_a_vine_and_a_stand_on_one_site_share_its_water_and_water_is_conserved() {
    let plan = Plan::wall(12, 10, 1, 8);
    let mut config = fixed_cover();
    config.latticevine.transpiration_m3_per_s = 1.0;
    let springturf = |flora: &mut Flora, world: &World| {
        let wood = flora.config().species(Species::Springturf).wood_max;
        assert!(flora.apply(
            world,
            Command::SeedOnFace {
                site: foot(0),
                species: Species::Springturf,
                wood,
            }
        ));
    };

    let mut alone_world = plan.world(1.0, false);
    let mut alone = Flora::new(config.clone());
    springturf(&mut alone, &alone_world);
    alone.step(&mut alone_world);
    let alone_got = alone.view().stand_at(foot(0)).expect("standing").water_m3;
    assert!(alone_got > 0.0, "fixture: a stand alone drinks");

    let mut world = plan.world(1.0, false);
    let mut flora = Flora::new(config);
    springturf(&mut flora, &world);
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 5.0);
    let pore0 = world.pore_m3();
    let core0 = world.view().ledger.transpiration_out;
    let flora0 = flora.view().ledger.transpired_m3;
    flora.step(&mut world);
    let stand_got = flora.view().stand_at(foot(0)).expect("standing").water_m3;
    let vine_got = vine(&flora, id).drank_m3;
    assert!(vine_got > 0.0, "the vine drinks: {vine_got}");
    assert!(
        stand_got > 0.0,
        "the stand still drinks beside a thirsty vine"
    );
    assert!(
        stand_got < alone_got,
        "they compete for one box: the stand got {stand_got} beside the vine, {alone_got} alone"
    );
    let drunk = stand_got + vine_got;
    let tol = 1e-9 * drunk;
    assert!(
        ((pore0 - world.pore_m3()) - drunk).abs() <= tol,
        "the soil lost exactly what the two drank"
    );
    assert!(
        ((world.view().ledger.transpiration_out - core0) - drunk).abs() <= tol,
        "the core books it as transpiration"
    );
    assert!(
        ((flora.view().ledger.transpired_m3 - flora0) - drunk).abs() <= tol,
        "the flora ledger agrees"
    );
    assert!(
        world.view().water_residual().abs() <= 1e-12,
        "the world's water closes: {:e}",
        world.view().water_residual()
    );
    assert_residuals(&flora, "after drinking");
}

// ------------------------------------------------------------------ 12. crop

/// `crop` thins a face's leafiness by exactly the leaf mass it hands over, bounded by the
/// ask and by the leaf there is, books it as consumed, and never takes the runner: the
/// face stays owned at leafiness 0 and then gives nothing.
#[test]
fn t12_crop_thins_leafiness_and_returns_the_mass_taken() {
    let plan = Plan::wall(12, 10, 1, 8);
    let world = plan.world(1.0, false);
    let config = frozen();
    let leaf_mass = config.latticevine.leaf_mass;
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 1.0);
    cover_column(&mut flora, &world, id, 0, 4..=4);
    let f = wf(4, 0);

    let out0 = flora.view().ledger.consumed_organic_out;
    let bite = flora
        .crop(f, 0.25 * leaf_mass)
        .expect("a leafy face gives a bite");
    assert!(
        (bite.organic - 0.25 * leaf_mass).abs() <= 1e-12,
        "a bite within the leaf is the ask: {}",
        bite.organic
    );
    let c = face(&flora, f).unwrap();
    assert!(
        (c.leafiness - 0.75).abs() <= 1e-12,
        "leafiness falls by bite / leaf_mass: {}",
        c.leafiness
    );
    let rest = flora.crop(f, 1e9).expect("the rest of the leaf");
    assert!(
        (rest.organic - 0.75 * leaf_mass).abs() <= 1e-12,
        "a greedy bite takes the leaf there is: {}",
        rest.organic
    );
    let c = face(&flora, f).expect("a cropped face is still covered: the runner stays");
    assert_eq!(c.owner, id, "and still owned");
    assert_eq!(c.leafiness, 0.0, "and bare");
    assert!(flora.crop(f, 1e9).is_none(), "a bare runner gives nothing");
    assert!(
        flora.crop(wf(6, 0), 1e9).is_none(),
        "an uncovered face gives nothing"
    );
    let booked = flora.view().ledger.consumed_organic_out - out0;
    assert!(
        (booked - (bite.organic + rest.organic)).abs() <= 1e-12,
        "the ledger books exactly the crop: {booked}"
    );
    assert_residuals(&flora, "after cropping");
}

// ------------------------------------------------------------------ 13. terrain edits

/// A face goes when its voxel stops being solid, or when its front fills with solid or
/// with water; the rest of the vine stays. A vine whose root support goes dies, and its
/// faces become unowned. The books close through each edit.
#[test]
fn t13_terrain_edits_remove_faces_and_losing_the_root_kills_the_vine() {
    let plan = Plan::wall(12, 14, 1, 10);
    let build = || {
        let world = plan.world(1.0, false);
        let mut flora = Flora::new(frozen());
        let id = seed(&mut flora, &world, foot(0), wf(3, 0), 1.0);
        cover_column(&mut flora, &world, id, 0, 4..=6);
        (flora, world, id)
    };
    let outer = wf(6, 0);
    let voxel_volume = plan.world(1.0, false).config().voxel_volume();

    for (arm, edit) in [
        (
            "voxel removed",
            WorldCommand::SetMaterial {
                x: 6,
                y: 6,
                z: 0,
                material: Material::Air,
            },
        ),
        (
            "front filled with rock",
            WorldCommand::SetMaterial {
                x: 5,
                y: 6,
                z: 0,
                material: Material::Rock,
            },
        ),
        (
            "front filled with water",
            WorldCommand::AddWater {
                x: 5,
                y: 6,
                z: 0,
                volume_m3: voxel_volume,
            },
        ),
    ] {
        let (mut flora, mut world, id) = build();
        assert!(
            face_eligible(&world.view(), outer),
            "{arm}: eligible before"
        );
        world.apply(edit);
        assert!(
            !face_eligible(&world.view(), outer),
            "{arm}: ineligible after"
        );
        flora.step(&mut world);
        assert_eq!(face(&flora, outer), None, "{arm}: the face is removed");
        for y in 3..=5 {
            assert_eq!(owner(&flora, wf(y, 0)), Some(id), "{arm}: the rest stays");
        }
        assert_residuals(&flora, arm);
    }

    let (mut flora, mut world, id) = build();
    world.apply(WorldCommand::SetMaterial {
        x: 5,
        y: 2,
        z: 0,
        material: Material::Air,
    });
    flora.step(&mut world);
    assert!(
        flora.view().cover.vine(id).is_none(),
        "a vine whose root support is gone dies"
    );
    assert!(
        flora
            .view()
            .cover
            .faces()
            .into_iter()
            .all(|c| c.owner != id),
        "and none of its faces stay owned"
    );
    for y in 3..=6 {
        assert_eq!(
            owner(&flora, wf(y, 0)),
            None,
            "{:?} is bare rock again",
            wf(y, 0)
        );
    }
    assert_residuals(&flora, "root lost");
}

// ------------------------------------------------------------------ 14. snapshot

/// A snapshot keeps every vine and every covered face as they were; the schema is bumped
/// past the pre-latticevine 5, and a schema-5 payload is refused.
#[test]
fn t14_a_snapshot_round_trip_keeps_the_cover_and_an_old_schema_is_refused() {
    let plan = Plan::wall(12, 14, 1, 10);
    let mut world = plan.world(1.0, false);
    let mut flora = Flora::new(fast());
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 2.0);
    cover_column(&mut flora, &world, id, 0, 4..=5);
    flora.crop(wf(5, 0), 0.05).expect("a bite");
    for _ in 0..5 {
        flora.step(&mut world);
    }

    let back = snapshot::decode(&snapshot::encode(&flora)).expect("its own format");
    assert_eq!(
        back.view().cover.vines(),
        flora.view().cover.vines(),
        "vines kept"
    );
    assert_eq!(
        back.view().cover.faces(),
        flora.view().cover.faces(),
        "faces kept"
    );
    assert_eq!(
        back.config().latticevine,
        flora.config().latticevine,
        "vine config kept"
    );

    assert!(
        snapshot::SCHEMA > 5,
        "the flora schema must be bumped for the cover (still {})",
        snapshot::SCHEMA
    );
    let bytes = snapshot::encode(&flora);
    let old = cubarium_voxel::statecodec::retag(&bytes, 5).expect("a named envelope");
    assert!(
        snapshot::decode(&old).is_err(),
        "a schema-5 world is refused"
    );
}

#[test]
fn wall_column_queries_track_additions_removals_and_rebuild_after_load() {
    let plan = Plan::wall(12, 14, 1, 10);
    let world = plan.world(1.0, false);
    let mut flora = Flora::new(fast());
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 2.0);
    let query = |flora: &Flora, x| {
        flora
            .view()
            .cover
            .wall_faces_in_columns(move |col| col == x)
            .collect::<BTreeSet<_>>()
    };
    let cold = snapshot::encode(&flora);
    assert_eq!(query(&flora, 6), BTreeSet::from([wf(3, 0)]));
    assert!(query(&flora, 5).is_empty());
    assert_eq!(
        snapshot::encode(&flora),
        cold,
        "warming the index is not saved"
    );

    assert!(flora.cover_face(&world, id, wf(4, 0), 1.0));
    assert_eq!(query(&flora, 6), BTreeSet::from([wf(3, 0), wf(4, 0)]));
    let back = snapshot::decode(&snapshot::encode(&flora)).expect("same schema");
    assert_eq!(
        query(&back, 6),
        query(&flora, 6),
        "a loaded cover builds its own index"
    );

    assert_eq!(flora.clear_vines_at(foot(0)), 1);
    assert!(
        query(&flora, 6).is_empty(),
        "removed faces leave the warm index"
    );
    seed(&mut flora, &world, foot(0), wf(3, 0), 2.0);
    assert_eq!(query(&flora, 6), BTreeSet::from([wf(3, 0)]));
}

// ------------------------------------------------------------------ 15. the view

/// `FloraView` gives the presenter, per covered face, its owner, leafiness, rooted flag,
/// the owner's dormancy and the spur phase — one entry per face, agreeing with the record.
#[test]
fn t15_the_view_exposes_owner_leafiness_rooted_dormant_and_spur_per_face() {
    let plan = Plan::wall(12, 14, 1, 10);
    let mut wet = plan.world(1.0, false);
    let mut dry = plan.world(0.0, false);
    let mut flora = Flora::new(frozen());
    let id = seed(&mut flora, &wet, foot(0), wf(3, 0), 1.0);
    cover_column(&mut flora, &wet, id, 0, 4..=5);
    flora.crop(wf(5, 0), 0.03).expect("a bite");
    flora.step(&mut wet);

    let check = |flora: &Flora, dormant: bool| {
        let view = flora.view();
        let draw = view.cover.draw();
        let faces = view.cover.faces();
        assert_eq!(draw.len(), 3, "one entry per covered face");
        assert_eq!(faces.len(), 3);
        for (d, c) in draw.iter().zip(&faces) {
            assert_eq!(d.face, c.face, "sorted by face, like the records");
            assert_eq!(d.owner, id);
            assert_eq!(d.leafiness, c.leafiness, "{:?}", d.face);
            assert_eq!(
                d.rooted,
                d.face == wf(3, 0),
                "{:?}: only the root face",
                d.face
            );
            assert_eq!(d.dormant, dormant, "{:?}: the owner's dormancy", d.face);
            assert_eq!(d.spur, c.spur, "{:?}", d.face);
        }
    };
    check(&flora, false);
    let leaves: Vec<f64> = flora
        .view()
        .cover
        .draw()
        .iter()
        .map(|d| d.leafiness)
        .collect();
    assert!(
        leaves[2] < leaves[0],
        "the bitten face reads thinner: {leaves:?}"
    );
    run_into_dormancy(&mut flora, &mut dry, id);
    check(&flora, true);
}

// ------------------------------------------------------------------ 18–22. stairs

/// A rock staircase whose risers look `dir` (a side): `steps` steps, each one voxel higher
/// than the last and `tread` voxels deep, climbing away from `dir`. Step `k`'s columns top
/// out at `y = 3 + k` over the soil floor and run across the whole other horizontal axis;
/// step 0's riser column is `at` along the climbing axis (x wrapped with the ring). Only the
/// top voxel of each step's first column carries an eligible `dir` face: its riser.
fn stair_into(p: &mut Plan, dir: FaceDir, at: i64, steps: u32, tread: u32) {
    let (ox, _, oz) = dir.offset();
    let (sign, along_x) = (-(ox + oz), ox != 0);
    let across = if along_x { p.depth } else { p.width };
    for k in 0..steps {
        for t in 0..tread {
            let along = at + sign * i64::from(k * tread + t);
            for a in 0..across {
                for y in 3..=3 + k {
                    if along_x {
                        let x = along.rem_euclid(i64::from(p.width));
                        p.set(x, y, a, Material::Rock);
                    } else {
                        p.set(i64::from(a), y, along as u32, Material::Rock);
                    }
                }
            }
        }
    }
}

/// Step `k`'s riser on row `across` (z for an x staircase, x for a z staircase), for a
/// staircase built by [`stair_into`].
fn riser(p: &Plan, dir: FaceDir, at: i64, tread: u32, k: u32, across: u32) -> Face {
    let (ox, _, oz) = dir.offset();
    let along = at - (ox + oz) * i64::from(k * tread);
    if ox != 0 {
        Face::new(
            along.rem_euclid(i64::from(p.width)) as u32,
            3 + k,
            across,
            dir,
        )
    } else {
        Face::new(across, 3 + k, along as u32, dir)
    }
}

/// The soil support face at the foot of step 0's riser: under the riser's front voxel.
fn stair_foot(first: Face, p: &Plan) -> Site {
    let (ox, _, oz) = first.dir.offset();
    Site {
        x: (i64::from(first.x) + ox).rem_euclid(i64::from(p.width)) as u32,
        y: 2,
        z: (i64::from(first.z) + oz) as u32,
    }
}

/// Step `steps` times or until `stop` holds.
fn step_until(flora: &mut Flora, world: &mut World, steps: usize, stop: impl Fn(&Flora) -> bool) {
    for _ in 0..steps {
        if stop(flora) {
            return;
        }
        flora.step(world);
    }
}

/// A founder at the foot of a rock staircase of one-voxel steps and one-voxel treads climbs
/// it riser by riser: stair adjacency carries the runner from each riser to the one above,
/// across the tread whose air voxel sits on the lower riser's own voxel. The treads are
/// rock (no free soil for a sister, and the floor soil at the foot is the founder's own
/// root), so every riser it covers is the founder's own: one plant, not a colony. And no
/// other face is reachable — the risers are the only eligible faces the cover can walk to —
/// so the cover is exactly the risers climbed.
///
/// ```text
///   y 8                   R      step 5's riser (11, 8) NegX, fronting (10, 8)
///   y 5         R R R R R R
///   y 4       R R R R R R R      step 1's riser (7, 4) NegX, fronting (6, 4) on step 0
///   y 3     R R R R R R R R      step 0's riser (6, 3) NegX, fronting (5, 3)
///   y 2   S S S S S S S S S      root: the foot (5, 2)
///        x=5 6 7 8 9 ...
/// ```
#[test]
fn t18_a_founder_at_a_staircase_foot_climbs_one_voxel_steps_as_one_plant() {
    let (dir, at, steps) = (FaceDir::NegX, 6, 6);
    let mut plan = Plan::new(20, 16, 1);
    stair_into(&mut plan, dir, at, steps, 1);
    let risers: Vec<Face> = (0..steps).map(|k| riser(&plan, dir, at, 1, k, 0)).collect();
    let mut world = plan.world(1.0, false);
    let view = world.view();
    for &r in &risers {
        assert!(
            face_eligible(&view, r),
            "fixture: {r:?} is an eligible riser"
        );
    }
    let mut flora = Flora::new(fast());
    let id = seed(
        &mut flora,
        &world,
        stair_foot(risers[0], &plan),
        risers[0],
        1.0,
    );
    let top = *risers.last().unwrap();
    step_until(&mut flora, &mut world, 400, |f| owner(f, top).is_some());
    let covered: BTreeSet<Face> = flora.view().cover.faces().iter().map(|c| c.face).collect();
    assert!(
        covered.contains(&risers[3]),
        "a watered, lit founder must climb at least three one-voxel steps in 400 ticks; it \
         covers {covered:?}"
    );
    assert!(
        covered.contains(&top),
        "and nothing stops it short of the top riser {top:?}: it covers {covered:?}"
    );
    let expect: BTreeSet<Face> = risers.iter().copied().collect();
    assert_eq!(covered, expect, "the cover is exactly the risers");
    for r in &risers {
        assert_eq!(
            owner(&flora, *r),
            Some(id),
            "{r:?} belongs to the founder itself"
        );
    }
    assert_eq!(
        flora.view().cover.vines().len(),
        1,
        "rock treads root no sister: one plant"
    );
    assert_residuals(&flora, "after the staircase climb");
}

/// Crossing a step is an ordinary spread: a vine whose economy is stopped (no income, no
/// upkeep) and whose purse buys exactly three new faces at the ordinary price — the runner
/// `spread_cost` plus leaf up to `contest_threshold` — covers exactly three more risers, and
/// its reserve drops by exactly three prices. No surcharge for the tread.
#[test]
fn t19_crossing_a_step_costs_the_ordinary_spread_cost_and_nothing_more() {
    let (dir, at, steps) = (FaceDir::NegX, 6, 6);
    let mut plan = Plan::new(20, 16, 1);
    stair_into(&mut plan, dir, at, steps, 1);
    let risers: Vec<Face> = (0..steps).map(|k| riser(&plan, dir, at, 1, k, 0)).collect();
    let mut world = plan.world(1.0, false);
    let mut config = frozen();
    config.latticevine.spread_cost = 0.2;
    // The whole purse is for spreading: no flowering share held back.
    config.latticevine.spread_hold = 0.0;
    let v = &config.latticevine;
    let price = v.spread_cost + v.contest_threshold * v.leaf_mass;
    let start = 3.5 * price;
    let mut flora = Flora::new(config);
    let id = seed(
        &mut flora,
        &world,
        stair_foot(risers[0], &plan),
        risers[0],
        start,
    );
    for _ in 0..40 {
        flora.step(&mut world);
    }
    let covered: BTreeSet<Face> = flora.view().cover.faces().iter().map(|c| c.face).collect();
    let expect: BTreeSet<Face> = risers[..4].iter().copied().collect();
    assert_eq!(
        covered, expect,
        "three prices buy exactly the three risers above the root"
    );
    let left = vine(&flora, id).reserve;
    assert!(
        (left - (start - 3.0 * price)).abs() < 1e-12,
        "three step crossings cost three ordinary prices ({price} each): {start} → {left}"
    );
    assert_residuals(&flora, "after buying three steps");
}

/// A tread two voxels deep is not crossed: the next riser's front voxel sits on the tread,
/// not on the lower riser's voxel, so it is not stair-adjacent. The cover spreads along the
/// bottom riser row (three slabs, proof that the vine is growing and has reserve to spend)
/// and never leaves it.
#[test]
fn t20_a_tread_two_voxels_deep_is_not_crossed() {
    let (dir, at, steps, tread, depth) = (FaceDir::NegX, 6, 4, 2, 3);
    let mut plan = Plan::new(24, 16, depth);
    stair_into(&mut plan, dir, at, steps, tread);
    let mut world = plan.world(1.0, false);
    let view = world.view();
    for k in 0..steps {
        let r = riser(&plan, dir, at, tread, k, 1);
        assert!(
            face_eligible(&view, r),
            "fixture: {r:?} is an eligible riser"
        );
    }
    let bottom: BTreeSet<Face> = (0..depth)
        .map(|z| riser(&plan, dir, at, tread, 0, z))
        .collect();
    let first = riser(&plan, dir, at, tread, 0, 1);
    let mut flora = Flora::new(fast());
    let id = seed(&mut flora, &world, stair_foot(first, &plan), first, 1.0);
    let lineage = vine(&flora, id).lineage;
    for _ in 0..400 {
        flora.step(&mut world);
        let covered = lineage_faces(&flora, lineage);
        assert!(
            covered.is_subset(&bottom),
            "the cover left the bottom riser row across a two-voxel tread: {covered:?}"
        );
    }
    assert_eq!(
        lineage_faces(&flora, lineage),
        bottom,
        "the vine grew along the whole bottom row, so it had the reserve to cross"
    );
}

/// No wall anywhere in `world` is three eligible faces tall: the pre-stair founder rule
/// (a foot under three stacked faces) finds nothing.
fn assert_no_tall_wall(world: &World) {
    let view = world.view();
    let c = view.config;
    for x in 0..c.width {
        for z in 0..c.depth {
            for y in 0..c.height.saturating_sub(2) {
                for d in FaceDir::SIDES {
                    let tall = (0..3).all(|dy| face_eligible(&view, Face::new(x, y + dy, z, d)));
                    assert!(
                        !tall,
                        "fixture: a wall three faces tall at ({x}, {y}, {z}) {d:?}"
                    );
                }
            }
        }
    }
}

/// A world whose only relief is a stepped mound of one-voxel steps — no wall two faces
/// tall — gets founders: the foot rule climbs its chain of three faces up the stair
/// (planar up where eligible, else stair up), so the floor soil at either foot is a
/// candidate. And a soil summit over rock steps, on a rock floor (no soil anywhere else),
/// roots its founder on the lip: the ledge's own side with the stair-down riser as the face
/// below it.
///
/// ```text
///   y 6         R R          the summit, two columns (soil in the lip variant)
///   y 5       R R R R
///   y 4     R R R R R R
///   y 3   R R R R R R R R    x = 4..=11, a NegX stair up and a PosX stair down
///   y 2   floor (soil; rock in the lip variant)
/// ```
#[test]
fn t21_founders_root_at_the_foot_of_a_staircase_and_on_a_lip_over_one() {
    let (steps, up, down) = (4u32, 4i64, 11i64);
    let mut plan = Plan::new(24, 16, 1);
    stair_into(&mut plan, FaceDir::NegX, up, steps, 1);
    stair_into(&mut plan, FaceDir::PosX, down, steps, 1);
    let mut config = fast();
    config.latticevine.founders = 4;
    config.latticevine.founder_reserve = 1.0;

    // Foot: rock steps on the soil floor.
    let world = plan.world(1.0, false);
    assert_no_tall_wall(&world);
    let mut flora = Flora::new(config.clone());
    let rooted = flora.seed_vine_founders(&world);
    assert!(
        rooted >= 1,
        "a one-voxel staircase must root a founder at its foot; rooted {rooted}"
    );
    let feet = [
        stair_foot(riser(&plan, FaceDir::NegX, up, 1, 0, 0), &plan),
        stair_foot(riser(&plan, FaceDir::PosX, down, 1, 0, 0), &plan),
    ];
    for v in flora.view().cover.vines() {
        assert!(feet.contains(&v.root), "a founder roots at a foot: {v:?}");
        assert_eq!(v.root_face.y, 3, "on the bottom riser: {v:?}");
    }
    assert_eq!(flora.view().cover.vines().len(), rooted);

    // Lip: a soil summit over rock steps on a rock floor.
    let mut lip = plan.clone();
    for x in 0..lip.width as i64 {
        for y in 1..=2 {
            lip.set(x, y, 0, Material::Rock);
        }
    }
    let summit = 3 + steps - 1;
    let tops = [
        riser(&lip, FaceDir::NegX, up, 1, steps - 1, 0),
        riser(&lip, FaceDir::PosX, down, 1, steps - 1, 0),
    ];
    for t in tops {
        assert_eq!(t.y, summit);
        lip.set(i64::from(t.x), t.y, 0, Material::Soil);
    }
    let world = lip.world(1.0, false);
    assert_no_tall_wall(&world);
    let mut flora = Flora::new(config);
    let rooted = flora.seed_vine_founders(&world);
    assert!(
        rooted >= 1,
        "a soil summit over one-voxel steps must root a founder on its lip; rooted {rooted}"
    );
    for v in flora.view().cover.vines() {
        assert!(
            tops.contains(&v.root_face),
            "the lip founder starts on the summit's own riser: {v:?}"
        );
        assert_eq!(
            (v.root.x, v.root.y, v.root.z),
            (v.root_face.x, v.root_face.y, v.root_face.z),
            "rooted on the lip, the riser's own voxel: {v:?}"
        );
    }
}

/// Stair adjacency is the same rule for all four sides: a three-step staircase with its
/// risers looking each way is climbed to the top. The x staircases stand one across the
/// ring's seam (x wraps); the z staircases end flush against the world's z walls, where the
/// step beyond the top riser leaves the world and is dropped (no wrap in z), so the cover
/// stays on eligible faces inside the world.
#[test]
fn t22_every_side_direction_climbs_stairs_across_the_x_seam_and_stops_at_the_z_walls() {
    let steps = 3;
    let cases: [(FaceDir, u32, u32, i64); 5] = [
        (FaceDir::NegX, 16, 1, 6),
        (FaceDir::PosX, 16, 1, 10),
        (FaceDir::NegX, 16, 1, 15), // columns 15, 0, 1: across the seam
        (FaceDir::NegZ, 3, 6, 3),   // columns z = 3, 4, 5: the top at the far wall
        (FaceDir::PosZ, 3, 6, 2),   // columns z = 2, 1, 0: the top at the near wall
    ];
    for (dir, width, depth, at) in cases {
        let mut plan = Plan::new(width, 12, depth);
        stair_into(&mut plan, dir, at, steps, 1);
        let risers: Vec<Face> = (0..steps).map(|k| riser(&plan, dir, at, 1, k, 0)).collect();
        let mut world = plan.world(1.0, false);
        let mut flora = Flora::new(fast());
        let id = seed(
            &mut flora,
            &world,
            stair_foot(risers[0], &plan),
            risers[0],
            1.0,
        );
        let top = risers[steps as usize - 1];
        step_until(&mut flora, &mut world, 300, |f| owner(f, top).is_some());
        assert_eq!(
            owner(&flora, top),
            Some(id),
            "{dir:?} stair from {at}: the founder must climb to {top:?}; it covers {:?}",
            flora.view().cover.faces_of(id)
        );
        for r in &risers {
            assert_eq!(owner(&flora, *r), Some(id), "{dir:?}: {r:?} climbed");
        }
        let view = world.view();
        for c in flora.view().cover.faces() {
            assert!(
                face_eligible(&view, c.face) && c.face.dir == dir,
                "{dir:?}: the cover holds only this staircase's eligible risers, not {:?}",
                c.face
            );
        }
    }
}

/// **Vine products carry mineral** (the minimal gut's repair 3 item 2): a vine draws
/// soluble mineral from its root's site into its own store, up to
/// `VineConfig::mineral_fraction` of its tissue; its nectar (and fruit and cropped leaf)
/// carry `mineral_fraction` of their organic matter out of that store, never more than it
/// holds; a vine whose store and root are empty gives mineral-free food. The books close
/// throughout.
#[test]
fn t_mineral_vine_products_carry_mineral_from_the_vines_store() {
    let plan = Plan::wall(12, 16, 1, 12);
    let mut sky = plan.world(1.0, false);
    let mut rain = plan.world(1.0, true);
    let mut config = fixed_cover();
    config.latticevine.flower_s = 1.0;
    config.latticevine.fruit_s = 1.0;
    let fraction = config.latticevine.mineral_fraction;
    assert!(fraction > 0.0, "a vine's tissue carries mineral");
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &sky, foot(0), wf(3, 0), 100.0);
    cover_column(&mut flora, &sky, id, 0, 4..=10);
    assert_eq!(vine(&flora, id).mineral, 0.0, "a founder arrives with no mineral");
    flora.step(&mut rain);
    for _ in 0..ticks(1.0) {
        flora.step(&mut sky);
    }
    let v = vine(&flora, id);
    assert!(v.mineral > 0.0, "it drew mineral from its root: {}", v.mineral);
    assert_residuals(&flora, "after drawing mineral");

    // A flower somewhere on the wall: its nectar carries the fraction out of the store.
    let flowering = (3..=10).map(|y| wf(y, 0)).find(|&f| {
        face(&flora, f).is_some_and(|c| c.spur == SpurPhase::Flower && c.nectar > 0.0)
    });
    let mut t = 0;
    let mut flowering = flowering;
    while flowering.is_none() && t < ticks(10.0) {
        flora.step(&mut sky);
        flowering = (3..=10).map(|y| wf(y, 0)).find(|&f| {
            face(&flora, f).is_some_and(|c| c.spur == SpurPhase::Flower && c.nectar > 0.0)
        });
        t += 1;
    }
    let f = flowering.expect("fixture: a face flowers after the shower");
    let store = vine(&flora, id).mineral;
    let took = flora.take_nectar(f, 1e9).expect("nectar");
    let want = (fraction * took.organic).min(store);
    assert!(took.mineral > 0.0, "nectar carries mineral");
    assert!((took.mineral - want).abs() <= 1e-15, "{} against {want}", took.mineral);
    assert!(
        (vine(&flora, id).mineral - (store - took.mineral)).abs() <= 1e-15,
        "out of the vine's store"
    );
    assert_residuals(&flora, "after a sip");

    // An empty store and an empty root: mineral-free food.
    let mut flora2 = Flora::new(fixed_cover());
    let id2 = seed(&mut flora2, &sky, foot(0), wf(3, 0), 100.0);
    cover_column(&mut flora2, &sky, id2, 0, 4..=10);
    let leaf = flora2.crop(wf(5, 0), 1e-3).expect("a crop");
    assert_eq!(leaf.mineral, 0.0, "a vine with nothing in its store gives mineral-free leaf");
}

// ------------------------------------------------------------------ sisters before spreading

/// **A vine with faces still to take roots a sister first** (plants-flowering-vines
/// 2026-10-03, Part B 1). A wall six slabs long; one vine covering its bottom row
/// (`y = 3`, slabs 0..=5), so slab 5 is five faces from the root along the cover and its
/// foot is free soil; open faces above every one. The economy stopped (no income or
/// upkeep), no flowering hold, a purse that pays one sister (0.5) or several faces (0.23
/// each), never both. One spread check: the sister roots, at a foot along the wall. (The
/// old order spent the purse on four faces and looked for a sister with the 0.08 left,
/// so a vine on a wall it had not finished never rooted one.)
#[test]
fn t23_a_vine_with_faces_still_to_take_roots_a_sister_first() {
    let plan = Plan::wall(12, 14, 6, 10);
    let mut world = plan.world(1.0, false);
    let mut config = frozen();
    config.latticevine.spread_cost = 0.2;
    config.latticevine.sister_cost = 0.5;
    config.latticevine.spread_hold = 0.0;
    let mut flora = Flora::new(config);
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 1.0);
    for z in 1..=5 {
        assert!(flora.cover_face(&world, id, wf(3, z), 1.0), "fixture: cover {:?}", wf(3, z));
    }
    let mut t = 0;
    while flora.view().cover.vines().len() == 1 && vine(&flora, id).reserve >= 0.5 {
        flora.step(&mut world);
        t += 1;
        assert!(t < 200, "fixture: a spread check comes within 10 s");
    }
    let vines = flora.view().cover.vines().to_vec();
    assert_eq!(vines.len(), 2, "a sister rooted before the purse went on faces: {vines:?}");
    let sister = vines.iter().find(|v| v.id != id).expect("the sister");
    assert_eq!((sister.root.x, sister.root.y), (5, 2), "at a foot along the wall: {sister:?}");
    assert!(sister.root.z >= 4, "at least four faces along the cover from the root: {sister:?}");
    assert_eq!(flora.view().cover.faces().len(), 6, "and no face was bought this check");
    assert_residuals(&flora, "after the sister");
}

// ------------------------------------------------------------ 24. the ground's real slope

/// The soil's holding angle as the world's config ships it.
fn default_hold() -> f64 {
    VoxelConfig::default().soil_hold_deg
}

/// VINE-SLOPE (Wrysk 2026-12-14): a gentle slope drawn as one-voxel risers over treads two,
/// three and four voxels deep is ground soil holds on, so no riser is the vine's: none is
/// eligible at the shipped holding angle, a founder seeded on the bottom one is refused, and
/// the founders and every vine they start never take one. Each riser is still an open face
/// (solid, air in front): only the slope keeps the vine off.
#[test]
fn t24_a_staircase_of_one_voxel_risers_on_treads_of_two_to_four_carries_no_vine() {
    let (dir, at, steps) = (FaceDir::NegX, 6, 5u32);
    for tread in 2..=4 {
        let mut plan = Plan::new(40, 16, 1).held(default_hold());
        stair_into(&mut plan, dir, at, steps, tread);
        let risers: Vec<Face> = (0..steps).map(|k| riser(&plan, dir, at, tread, k, 0)).collect();
        let mut world = plan.world(1.0, false);
        let view = world.view();
        let hold = view.config.soil_hold_deg;
        for &r in &risers {
            let a = view.ground_slope_deg(r.x, r.y, r.z, r.dir.offset());
            assert!(face_exposed(&view, r), "fixture: tread {tread}: {r:?} is an open riser");
            assert!(
                !face_eligible(&view, r),
                "tread {tread}: {r:?} reads {a:?} degrees, under the holding angle {hold}: no vine"
            );
        }
        let mut config = fast();
        config.latticevine.founders = 4;
        config.latticevine.founder_reserve = 1.0;
        let mut flora = Flora::new(config);
        let first = VineSeed { root: stair_foot(risers[0], &plan), first: risers[0], reserve: 1.0, lineage: None };
        assert!(flora.seed_vine(&world, first).is_none(), "tread {tread}: a founder on the bottom riser is refused");
        flora.seed_vine_founders(&world);
        for _ in 0..200 {
            flora.step(&mut world);
        }
        let covered: Vec<Face> = flora.view().cover.faces().iter().map(|c| c.face).filter(|f| risers.contains(f)).collect();
        assert!(covered.is_empty(), "tread {tread}: risers covered {covered:?}");
        assert_residuals(&flora, "a gentle staircase");
    }
}

/// VINE-SLOPE: a wall of the ground eight voxels tall is too steep for soil from its foot to
/// its top: every face of it is eligible at the shipped holding angle, and a founder at its
/// foot climbs it to the top.
#[test]
fn t25_a_vertical_wall_eight_voxels_tall_carries_vine() {
    let plan = Plan::cliff(24, 16, 1, 6, 10, 10).held(default_hold());
    let mut world = plan.world(1.0, false);
    let view = world.view();
    let hold = view.config.soil_hold_deg;
    let wall: Vec<Face> = (3..=10).map(|y| wf(y, 0)).collect();
    for &f in &wall {
        let a = view.ground_slope_deg(f.x, f.y, f.z, f.dir.offset());
        assert!(face_eligible(&view, f), "{f:?} reads {a:?} degrees, at or above {hold}: the vine's");
    }
    let mut flora = Flora::new(fast());
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 1.0);
    let top = wf(10, 0);
    step_until(&mut flora, &mut world, 600, |f| owner(f, top).is_some());
    for &f in &wall {
        assert_eq!(owner(&flora, f), Some(id), "{f:?} climbed");
    }
    assert_residuals(&flora, "a tall wall climbed");
}

/// VINE-SLOPE: a dig that turns a wall into a gentle step drops the vine on the face left
/// standing, at the next step, as a face lost to a terrain edit is: its matter falls as
/// litter on the ground (VINE-LITTER), nothing booked out of the world, the books closed. The face is still open (solid,
/// air in front): only its slope changed. The vine's slope verdict was read before the
/// dig, so this is also the kept verdict cleared by the edit.
#[test]
fn t26_digging_a_wall_into_a_gentle_slope_drops_its_vine_with_the_books_closed() {
    let plan = Plan::cliff(24, 16, 1, 6, 10, 5).held(default_hold());
    let mut world = plan.world(1.0, false);
    let mut flora = Flora::new(fixed_cover());
    let id = seed(&mut flora, &world, foot(0), wf(3, 0), 1.0);
    cover_column(&mut flora, &world, id, 0, 4..=5);
    flora.step(&mut world);
    for y in 3..=5 {
        assert_eq!(owner(&flora, wf(y, 0)), Some(id), "fixture: {:?} covered on a wall three tall", wf(y, 0));
    }
    assert_residuals(&flora, "before the dig");
    let (lost0, removed0, litter0) = {
        let l = &flora.view().ledger;
        (l.vine_faces_lost, l.removed_organic_out, l.vine_litter)
    };
    let organic: f64 = {
        let vc = &flora.config().latticevine;
        (3..=5)
            .map(|y| face(&flora, wf(y, 0)).expect("covered"))
            .map(|c| c.leafiness * vc.leaf_mass + vc.runner_mass + c.nectar + c.fruit)
            .sum()
    };

    // Dig the wall down to one voxel: a lone step on level ground.
    for x in 6..16 {
        for y in 4..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Air });
        }
    }
    let view = world.view();
    let low = wf(3, 0);
    assert!(face_exposed(&view, low), "the face left standing is still open");
    assert!(
        !face_eligible(&view, low),
        "and gentle: {:?} degrees",
        view.ground_slope_deg(low.x, low.y, low.z, low.dir.offset())
    );
    flora.step(&mut world);
    assert_eq!(face(&flora, low), None, "the vine leaves the gentle step");
    let l = &flora.view().ledger;
    assert_eq!(l.vine_faces_lost - lost0, 3, "three faces lost: two with their voxels, one to the slope");
    assert_eq!(l.removed_organic_out, removed0, "nothing booked out of the world");
    let fell = l.vine_litter - litter0;
    assert!(fell >= organic - 1e-12, "the three faces' matter fell as litter: {fell} of at least {organic}");
    assert_residuals(&flora, "after the dig");
}

/// VINE-SLOPE: the holding angle is the boundary. A riser of a gentle staircase is the
/// vine's at a holding angle equal to its slope (at or above it) and not just above it; and
/// raising the angle on a loaded world drops a face covered under the lower one at the next
/// step, the books closed.
#[test]
fn t27_the_holding_angle_moves_the_boundary() {
    let (dir, at, steps, tread) = (FaceDir::NegX, 6, 5u32, 2u32);
    let mut plan = Plan::new(40, 16, 1);
    stair_into(&mut plan, dir, at, steps, tread);
    let r = riser(&plan, dir, at, tread, 2, 0);
    let a = plan.clone().held(default_hold()).world(1.0, false).view().ground_slope_deg(r.x, r.y, r.z, r.dir.offset()).expect("a slope");
    assert!(a > 0.0 && a < default_hold(), "fixture: a riser gentler than the shipped angle, {a}");
    let at_world = plan.clone().held(a).world(1.0, false);
    assert!(face_eligible(&at_world.view(), r), "at its own slope the riser is the vine's");
    let above = plan.clone().held(a + 0.5).world(1.0, false);
    assert!(!face_eligible(&above.view(), r), "half a degree above it, soil holds");

    let mut world = at_world;
    let mut flora = Flora::new(fixed_cover());
    let id = seed(&mut flora, &world, Site { x: r.x - 1, y: r.y - 1, z: 0 }, r, 1.0);
    flora.step(&mut world);
    assert_eq!(owner(&flora, r), Some(id), "fixture: covered at the lower angle");
    let lost0 = flora.view().ledger.vine_faces_lost;
    world
        .set_loaded_knob("world.soil_hold_deg", cubarium_voxel::registry::toml::Value::Float(a + 0.5))
        .expect("the holding angle changes on a loaded world");
    flora.step(&mut world);
    assert_eq!(face(&flora, r), None, "raised past its slope, the riser is soil's again");
    assert_eq!(flora.view().ledger.vine_faces_lost - lost0, 1);
    assert_residuals(&flora, "after the angle moved");
}
