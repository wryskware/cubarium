//! **FRUIT-BUNCH, the independent pass: a bite at a vine bunch** (BUNCH-TESTS, 2026-12-07).
//! From the requirement: an eater's bite at a vine bunch is `VineConfig::bunch_handful`
//! ordinary fruit bites, no more than its gut has room for nor than the bunch holds; a bite at
//! a stand's fruit is unchanged; nothing is made or lost.
//!
//! The eater is a hungry seedporter that walks into a rock wall's vine-covered column, climbs
//! it and holds still feeding (a [`Scripted`] body). The vine's fruit is put on its faces by
//! hand ([`Flora::set_spur`], booked as seeded) and the plants are never stepped, so the
//! stock is exactly what the test set. Blooms are off, so every face is a bunch of its own
//! (the bite does not depend on where bunches hang). Every knob read is set here.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{
    Actions, Command, Fauna, FaunaConfig, Food, Founder, MobilityMode, Pose, Scripted, StartingStores,
};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, SpurPhase, VineSeed};

const V: f64 = 0.25;
const SP: Founder = Founder::Seedporter;
const EAST: f64 = std::f64::consts::FRAC_PI_2;
/// The top of a plain column's support face `y = 2`.
const SURFACE: f64 = 0.75;
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.3 };

fn plain(day: DayClock) -> World {
    let mut world = World::empty(VoxelConfig { width: 16, height: 20, depth: 5, voxel_m: V, seed: 3, day, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..5 {
        for x in 0..16 {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The flora config both fixtures start from: no decomposition, vines that never spread,
/// cycle or drop fruit, blooms off, a bite at a bunch `handful` ordinary bites.
fn flora_config(handful: f64) -> FloraConfig {
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, ..FloraConfig::default() };
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.spur_share = 0.0;
    v.fruit_s = 1e6;
    v.faces_per_bloom = 0.0;
    v.bunch_square = 4;
    v.bunch_handful = handful;
    c
}

/// A rock wall at `x = 6` (`y = 1..=12`, every `z`) whose west faces `y = 3..=10` at `z = 2`
/// are one vine's, each hanging `stock` of fruit. The world, the plants and the faces.
fn vine_wall(handful: f64, stock: f64) -> (World, Flora, Vec<Face>) {
    let mut world = plain(DayClock { mode: DayMode::Off, ..DayClock::default() });
    for z in 0..5 {
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    let mut flora = Flora::new(flora_config(handful));
    let first = Face::new(6, 3, 2, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z: 2 }, first, reserve: 100.0, lineage: None }).expect("fixture: the vine");
    let mut faces = vec![first];
    for y in 4..=10 {
        let f = Face::new(6, y, 2, FaceDir::NegX);
        assert!(flora.cover_face(&world, id, f, 1.0), "fixture: cover {f:?}");
        faces.push(f);
    }
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Fruit, stock), "fixture: fruit on {f:?}");
    }
    (world, flora, faces)
}

fn hold(fauna: &mut Fauna, id: u64, forward: f64, feed: f64) {
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward, turn: 0.0, feed }]))));
}

fn fruit_bites(fauna: &Fauna) -> u64 {
    fauna.view().ledger.bites_by_food[Food::Fruit.index()]
}

fn fruit_eaten(fauna: &Fauna) -> f64 {
    fauna.view().ledger.eaten_by_food[Food::Fruit.index()]
}

/// Both layers' books close, and what the plants lost is what the animals booked eating less
/// what they put back.
fn books_close(fauna: &Fauna, flora: &Flora, flora_organic_before: f64, what: &str) {
    let av = fauna.view();
    let fv = flora.view();
    for (name, got, want) in [
        ("fauna organic", av.organic(), av.ledger.expected_organic()),
        ("fauna energy", av.energy(), av.ledger.expected_energy()),
        ("flora organic", fv.organic(), fv.ledger.expected_organic()),
        ("flora energy", fv.energy(), fv.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "{what}: the {name} books close: {got} against {want}");
    }
    let lost = flora_organic_before - fv.organic();
    let net = av.ledger.eaten_organic_in - av.ledger.deposited_organic_out;
    assert!((lost - net).abs() <= 1e-12 * lost.abs().max(1.0), "{what}: the plants lost {lost}, the animals booked {net}");
}

/// What a seedporter's first bite at the wall took, and the state around it.
struct FirstBite {
    /// The organic the first bite booked eaten (0 when none came in the feeding window).
    eaten: f64,
    /// The gut's room (capacity less the stomach) and the bite's spill share, read on the
    /// tick before the bite.
    room: f64,
    spill: f64,
    /// Each face's fruit before and after.
    before: Vec<f64>,
    after: Vec<f64>,
}

/// The seedporter walks into the wall from `(3, 2)`, climbs a quarter metre up the vine, then
/// feeds until its first fruit bite or 40 ticks. The books are checked on the way out.
fn first_bite(handful: f64, stock: f64) -> FirstBite {
    let (world, mut flora, faces) = vine_wall(handful, stock);
    let organic = flora.view().organic();
    let fruit = |flora: &Flora| faces.iter().map(|&f| flora.view().cover.face(f).expect("covered").fruit).collect::<Vec<_>>();
    let before = fruit(&flora);
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 3, z: 2, founder: SP, stores: HUNGRY, heading_rad: EAST }));
    let id = fauna.view().ledger.births - 1;
    hold(&mut fauna, id, 1.0, 0.0);
    let mut t = 0;
    while t < 150 {
        let a = *fauna.view().animal(id).expect("alive");
        if a.mobility.mode == MobilityMode::Climb && a.pose.y_m >= SURFACE + V {
            break;
        }
        fauna.step(&world, &mut flora);
        t += 1;
    }
    assert_eq!(fauna.view().animal(id).expect("alive").mobility.mode, MobilityMode::Climb, "fixture: it climbs the vine ({t} ticks)");
    assert_eq!(fruit_bites(&fauna), 0, "fixture: no bite before it feeds");
    hold(&mut fauna, id, 0.0, 1.0);
    let phys = *fauna.config().founder(SP);
    let (mut room, mut eaten) = (0.0, 0.0);
    for _ in 0..40 {
        let a = *fauna.view().animal(id).expect("alive");
        room = (phys.gut.capacity(a.body) - a.stomach.organic()).max(0.0);
        let was = fruit_eaten(&fauna);
        fauna.step(&world, &mut flora);
        if fruit_bites(&fauna) > 0 {
            assert_eq!(fruit_bites(&fauna), 1, "one bite");
            eaten = fruit_eaten(&fauna) - was;
            break;
        }
    }
    books_close(&fauna, &flora, organic, &format!("handful {handful}, stock {stock}"));
    FirstBite { eaten, room, spill: phys.bite_spill_fraction.clamp(0.0, 1.0), before, after: fruit(&flora) }
}

/// **A bite at a vine bunch is `bunch_handful` ordinary bites, and a handful of 0 takes
/// nothing.** With fruit to spare (no face near empty) and a roomy gut, the first bite with a
/// handful of 3 is three times the first bite with a handful of 1 (the same body, the same
/// tick, the same stock in reach: the bite is linear in its effort); with 0 there is no bite
/// and every face keeps its fruit. The books close in each. Distinguishes a handful applied
/// to the take but not the gut's bite (or the other way), applied twice, or a 0 that still
/// takes an ordinary bite.
#[test]
fn a_bite_at_a_vine_bunch_is_bunch_handful_ordinary_bites() {
    let stock = 1e-2;
    let one = first_bite(1.0, stock);
    let three = first_bite(3.0, stock);
    assert!(one.eaten > 0.0, "fixture: a bite with a handful of 1");
    assert!(three.eaten < 0.5 * three.room / (1.0 - three.spill), "fixture: the gut's room ({}) does not bind a handful of 3 ({})", three.room, three.eaten);
    assert!(three.after.iter().all(|&q| q > 0.5 * stock), "fixture: no face near empty");
    assert!((three.eaten - 3.0 * one.eaten).abs() <= 1e-9 * three.eaten, "a handful of 3 is three bites: {} against 3 x {}", three.eaten, one.eaten);
    let none = first_bite(0.0, stock);
    assert_eq!(none.eaten, 0.0, "a handful of 0 takes nothing");
    assert_eq!(none.after, none.before, "a handful of 0 leaves every face's fruit");
}

/// **A bite at a bunch stops at the gut's room and at what the bunch holds.** A handful of a
/// million: with fruit to spare the bite is what the gut has room for (after its spill), give
/// or take the tick's own change of body and stomach, and no face is emptied; with a few
/// crumbs (far less than the room) the bite empties the faces it draws on, takes no more than
/// they held, and leaves the others. The books close. Distinguishes a handful that overflows
/// the gut, or one that takes more than the bunch holds (fruit made from nothing).
#[test]
fn a_bite_at_a_bunch_stops_at_the_guts_room_and_the_bunchs_stock() {
    let plenty = first_bite(1e6, 1e-2);
    let cap = plenty.room / (1.0 - plenty.spill);
    assert!(plenty.eaten > 0.0 && plenty.eaten.is_finite(), "a bite: {}", plenty.eaten);
    assert!(plenty.eaten <= cap * (1.0 + 1e-3), "the bite {} fits the gut's room {cap}", plenty.eaten);
    assert!(plenty.eaten >= 0.98 * cap, "the gut's room is what stopped it: {} of {cap}", plenty.eaten);
    assert!(plenty.after.iter().all(|&q| q > 0.0), "with fruit to spare no face is emptied: {:?}", plenty.after);

    let crumb = 1e-7;
    let few = first_bite(1e6, crumb);
    assert!(8.0 * crumb < 0.01 * few.room, "fixture: the wall's fruit ({}) is far below the gut's room ({})", 8.0 * crumb, few.room);
    let emptied = few.after.iter().filter(|&&q| q == 0.0).count();
    assert!(emptied >= 1, "the bite empties the faces it draws on: {:?}", few.after);
    assert!(few.after.iter().all(|&q| q == 0.0 || q == crumb), "a face is emptied or untouched: {:?}", few.after);
    let took = (8 - few.after.iter().filter(|&&q| q == crumb).count()) as f64 * crumb;
    assert!((few.eaten - took).abs() <= 1e-9 * took, "the bite is what the emptied faces held: {} against {took}", few.eaten);
}

/// **A bite at a stand's fruit is not a handful.** A seedporter perched on a fruiting
/// lanternberry's crown takes the same first bite whatever `bunch_handful` says. Distinguishes
/// a handful applied to every fruit bite.
#[test]
fn a_bite_at_a_stands_fruit_ignores_bunch_handful() {
    let bite = |handful: f64| -> f64 {
        let mut world = plain(DayClock { start_hour: 12.0, ..DayClock::default() });
        let mut c = flora_config(handful);
        let lb = &mut c.lanternberry;
        lb.fruit_per_s = 1e-3;
        lb.fruit_cap = 2e-3;
        lb.fruit_drop_s = 1e9;
        lb.fruit_mineral_fraction = 0.01;
        lb.propagule_rate = 0.0;
        lb.flower_s = 0.0;
        lb.fruit_rest_s = 0.0;
        let mut flora = Flora::new(c);
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x: 8, z: 2, species: Plant::Lanternberry, wood }));
        let site = flora.view().stands.iter().find(|s| s.site.x == 8 && s.site.z == 2).expect("the stand").site;
        for _ in 0..60 {
            flora.step(&mut world);
        }
        assert!(flora.view().stand_at(site).expect("the stand").fruit > 0.0, "fixture: the stand hangs fruit");
        let top = flora.view().layers_at(site).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown");
        let organic = flora.view().organic();
        let mut fauna = Fauna::new(FaunaConfig::default());
        let pose = Pose { x: 8.5 * V, z: 2.5 * V, heading_rad: EAST, y_m: (top + 1) as f64 * V };
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: SP, stores: HUNGRY }));
        let id = fauna.view().ledger.births - 1;
        fauna.step(&world, &mut flora);
        assert_eq!(fauna.view().animal(id).expect("alive").mobility.mode, MobilityMode::Perched, "fixture: perched on the crown");
        hold(&mut fauna, id, 0.0, 1.0);
        let mut t = 0;
        while fruit_bites(&fauna) == 0 && t < 40 {
            fauna.step(&world, &mut flora);
            t += 1;
        }
        assert_eq!(fruit_bites(&fauna), 1, "fixture: one bite at the crown ({t} ticks)");
        books_close(&fauna, &flora, organic, &format!("stand, handful {handful}"));
        fruit_eaten(&fauna)
    };
    let one = bite(1.0);
    assert!(one > 0.0, "fixture: a bite");
    for handful in [0.0, 4.0] {
        assert_eq!(bite(handful), one, "a stand bite with a handful of {handful} is the ordinary bite");
    }
}
