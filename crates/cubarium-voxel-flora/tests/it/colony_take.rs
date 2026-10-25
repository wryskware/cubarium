//! **FLORA-TAKE-TESTS** (independent pass on FLORA-TAKE): the plants' side of colony felling,
//! digging and returning spoil conserves every stock and closes the books.
//!
//! The contract (`design/colony-p1-plan-2026-10-21.md` §2.2.5, §2.11, §10 items 7, 8, 12):
//! - `fell_stand(id)` splits the whole stand into `wood` (to the colony, booked
//!   `colony_*_out`), `litter` and `dead_wood` (set down on the stump's site), by the two
//!   fell fractions of the stand's wood; the parts sum to the stand in every currency;
//! - `excavate(site)` moves everything the face holds into a `DugParcel`, booked
//!   `colony_*_out`, and nothing from any other face; the next plant step then books
//!   nothing for that site;
//! - `expose(sites)` gives new faces ground entries with no mineral, so later lazy
//!   provisioning never adds mineral to them;
//! - `return_from_colony(site, parcel)` sets the parcel back without creating anything,
//!   booked `colony_*_in`; a refused return changes nothing and hands the parcel back;
//! - seeds follow `spoil_seeds`: ride (banked on the dump and able to sprout), rot (litter),
//!   vanish (booked out as removed, never silently lost);
//! - flora `SCHEMA` 45 refuses a schema-44 save.
//!
//! Expectations are computed in each test from the state before the operation (the stand's
//! own record, the face's own pools) and the closed identity `view() == ledger.expected_*`.
//! The closed identity alone cannot catch a transfer that is booked and moved by the same
//! wrong amount, so each test also checks the moved amounts and where they landed. Knobs
//! that matter are set explicitly; no shipped default is pinned. Energy comparisons add the
//! change in `heat_out`, because litter's energy cap may shed heat on any litter deposit.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    snapshot, Carcass, Command, Deposit, DepositKind, DugParcel, Flora, FloraConfig, FloraLedger,
    Ground, Site, SpoilSeeds, Species, Taken,
};

// ------------------------------------------------------------------------ helpers

/// [organic, mineral, energy] the whole plant layer holds.
fn stock(flora: &Flora) -> [f64; 3] {
    let v = flora.view();
    [v.organic(), v.mineral(), v.energy()]
}

fn t3(t: Taken) -> [f64; 3] {
    [t.organic, t.mineral, t.energy]
}

fn colony_out(l: &FloraLedger) -> [f64; 3] {
    [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out]
}

fn colony_in(l: &FloraLedger) -> [f64; 3] {
    [l.colony_organic_in, l.colony_mineral_in, l.colony_energy_in]
}

fn removed(l: &FloraLedger) -> [f64; 3] {
    [l.removed_organic_out, l.removed_mineral_out, l.removed_energy_out]
}

fn consumed(l: &FloraLedger) -> [f64; 3] {
    [l.consumed_organic_out, l.consumed_mineral_out, l.consumed_energy_out]
}

fn deposited(l: &FloraLedger) -> [f64; 3] {
    [l.deposited_organic_in, l.deposited_mineral_in, l.deposited_energy_in]
}

fn seeded(l: &FloraLedger) -> [f64; 3] {
    [l.seeded_organic_in, l.seeded_mineral_in, l.seeded_energy_in]
}

fn heat(flora: &Flora) -> f64 {
    flora.view().ledger.heat_out
}

/// Equal to rounding of the values involved (sums of a handful of f64s).
fn near(got: f64, want: f64, what: &str) {
    assert!(
        got.is_finite() && (got - want).abs() <= 1e-11 * (1.0 + got.abs().max(want.abs())),
        "{what}: {got} but must be {want}"
    );
}

fn near3(got: [f64; 3], want: [f64; 3], what: &str) {
    for (i, name) in ["organic", "mineral", "energy"].iter().enumerate() {
        near(got[i], want[i], &format!("{what} ({name})"));
    }
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The plant layer's closed identity in all three currencies.
fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, want) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!(
            got.is_finite() && (got - want).abs() <= 1e-9 * got.abs().max(1.0),
            "{when}: the {name} ledger must close: {got} against {want}"
        );
    }
}

/// The seed banks a parcel carries, by the view's own rule (energy = the species'
/// density × organic), computed here from the parcel's public fields.
fn parcel_seeds(parcel: &DugParcel, c: &FloraConfig) -> [f64; 3] {
    let mut s = [0.0; 3];
    for cohort in &parcel.seeds {
        s = add3(s, [
            cohort.organic,
            cohort.mineral,
            c.species(cohort.species).energy_density * cohort.organic,
        ]);
    }
    for cohort in &parcel.field_seeds {
        s = add3(s, [
            cohort.organic,
            cohort.mineral,
            c.species(cohort.species).energy_density * cohort.organic,
        ]);
    }
    if let Some(v) = parcel.vine_seeds {
        s = add3(s, [v.organic, v.mineral, c.latticevine.energy_density * v.organic]);
    }
    s
}

/// A soil plain `w` × `w`, two cells deep (`y` 1..=2, support faces at `y` = 2), at field
/// capacity, 0.25 m cells, noon (`tests/harvest_export.rs`).
fn plain(w: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 8,
        depth: w,
        voxel_m: 0.25,
        seed: 3,
        day: DayClock {
            start_hour: 12.0,
            ..DayClock::default()
        },
        ..VoxelConfig::default()
    });
    for z in 0..w {
        for x in 0..i64::from(w) {
            for y in 1..=2 {
                soil(&mut world, x, y, z);
            }
        }
    }
    world
}

fn soil(world: &mut World, x: i64, y: u32, z: u32) {
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    world.apply(WorldCommand::AddWater {
        x,
        y,
        z,
        volume_m3: m.field_capacity(Material::Soil) * cap,
    });
    world.apply(WorldCommand::SetMaterial {
        x,
        y,
        z,
        material: Material::Soil,
    });
}

/// The test settings every fixture starts from: an explicit, recognisable initial mineral
/// so lazy provisioning is visible in `seeded_mineral_in`.
fn config(spoil_seeds: SpoilSeeds) -> FloraConfig {
    FloraConfig {
        initial_mineral: 0.5,
        spoil_seeds,
        ..FloraConfig::default()
    }
}

const DIG: Site = Site { x: 2, y: 2, z: 2 };
const NEXT: Site = Site { x: 1, y: 2, z: 2 };
const DUMP: Site = Site { x: 5, y: 2, z: 5 };

/// A wet face [`DIG`] holding all a face can hold: a living vaulttree, a latticevine rooted
/// on it (against a one-cell wall at (3, 3, 2)), a shallow pool with film, litter, dead wood, carrion with a
/// carcass record, a stand seed bank and a vine seed bank. Its neighbour [`NEXT`] holds its
/// own bloomcrown and carrion.
fn populated(spoil_seeds: SpoilSeeds) -> (World, Flora) {
    let mut world = plain(8);
    soil(&mut world, 3, 3, 2);
    let mut c = config(spoil_seeds);
    c.film_seed_per_m2 = 0.4;
    let mut flora = Flora::new(c);
    let wood = flora.config().vaulttree.wood_max;
    assert!(flora.apply(&world, Command::Seed { x: 2, z: 2, species: Species::Vaulttree, wood }));
    assert!(flora.apply(&world, Command::Seed { x: 1, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    flora.paint_vine(&world, DIG, 1.0).expect("fixture: a vine rooted on the dug face");
    // A shallow pool on the dug face (between the film's depth bounds), so it is a wet face
    // and `seed_film` founds film on it.
    let c = flora.config();
    let depth = 0.5 * (c.film_wet_min_depth_m + c.film_max_depth_m);
    let area = world.config().voxel_m * world.config().voxel_m;
    world.apply(WorldCommand::AddWater { x: 2, y: 3, z: 2, volume_m3: depth * area });
    assert!(flora.seed_film(&world) > 0, "fixture: film on the wet face");
    for (site, kind, o, n, e) in [
        (DIG, DepositKind::Litter, 0.5, 0.03125, 1.0),
        (DIG, DepositKind::DeadWood, 1.0, 0.0625, 16.0),
        (DIG, DepositKind::Carrion, 0.75, 0.0625, 3.0),
        (NEXT, DepositKind::Carrion, 0.25, 0.015625, 1.0),
    ] {
        assert!(flora.deposit(site, Deposit { kind, organic: o, mineral: n, energy: e }));
    }
    assert!(flora.lay_carcass(DIG, Carcass { lineage: 1, heading_rad: 0.5, organic: 0.75 }));
    let e_b = flora.config().bloomcrown.energy_density;
    assert!(flora.deposit_seeds(DIG, Species::Bloomcrown, 0.25, 0.0078125, e_b * 0.25));
    let e_v = flora.config().latticevine.energy_density;
    assert!(flora.deposit_vine_seeds(DIG, 0.125, 0.00390625, e_v * 0.125));
    let g = flora.view().ground_at(DIG).expect("fixture: the dug face's ground").clone();
    assert!(g.film > 0.0 && g.carrion > 0.0 && !g.seeds.is_empty() && g.vine_seeds.is_some());
    assert!(flora.view().cover.vines().iter().any(|v| v.root == DIG));
    assert_eq!(flora.stands_at(DIG).len(), 1);
    closes(&flora, "fixture");
    (world, flora)
}

// -------------------------------------------------------------------------- felling

/// **A fell splits the whole stand, and only the wood leaves the plant layer.**
/// A lanternberry grown 60 noon ticks (so it holds fruit and reserve, not only wood) is
/// felled at three explicit fraction pairs, including both edges. Hand rules from the
/// contract: wood = fw·W and dead wood = fd·W of organic; litter is the rest of the stand's
/// material (foliage, reserve, fruit included); every part carries the stand's mineral and
/// energy per unit. The parts sum to the stand in all three currencies, the stump's site
/// gains exactly litter and dead wood, the layer loses exactly the wood, and the wood is
/// what `colony_*_out` books — no consumed, removed, deposited or seeded flow moves.
/// Catches: foliage/fruit/reserve lost or doubled, mineral or energy not following the
/// organic split, the stump booked as a deposit (or with seeded mineral), the wood booked
/// as consumed or removed, a fell that leaves the stand standing.
#[test]
fn felling_splits_every_stock_of_a_grown_stand_and_only_the_wood_leaves() {
    for (fw, fd) in [(0.6, 0.3), (1.0, 0.0), (0.0, 1.0)] {
        let mut world = plain(8);
        let mut c = config(SpoilSeeds::Vanish);
        c.fell_wood_fraction = fw;
        c.fell_dead_wood_fraction = fd;
        c.lanternberry.fruit_per_s = 1e-3;
        c.lanternberry.fruit_cap = 2e-3;
        c.lanternberry.fruit_drop_s = 1e9;
        c.lanternberry.flower_s = 0.0;
        c.lanternberry.fruit_cost = 1.0;
        let e = c.lanternberry.energy_density;
        let wood = c.lanternberry.wood_max;
        let mut flora = Flora::new(c);
        assert!(flora.apply(&world, Command::Seed { x: 4, z: 4, species: Species::Lanternberry, wood }));
        let site = Site { x: 4, y: 2, z: 4 };
        for _ in 0..60 {
            flora.step(&mut world);
        }
        let s = *flora.view().stand_at(site).expect("fixture: the stand");
        let when = format!("fell ({fw}, {fd})");
        assert!(s.fruit > 0.0 && s.reserve > 0.0 && s.foliage > 0.0, "{when}: fixture grown");
        let g0 = flora.view().ground_at(site).cloned().unwrap_or_else(|| Ground::new(site, 0.0));
        let l0 = flora.view().ledger.clone();
        let (total0, heat0) = (stock(&flora), heat(&flora));

        let split = flora.fell_stand(s.id).expect("a standing stand fells");
        let m = s.material();
        let whole = [m, s.mineral, e * m];
        let sum = add3(add3(t3(split.wood), t3(split.litter)), t3(split.dead_wood));
        near3(sum, whole, &format!("{when}: the three parts sum to the stand"));
        near(split.wood.organic, fw * s.wood, &format!("{when}: wood"));
        near(split.dead_wood.organic, fd * s.wood, &format!("{when}: dead wood"));
        near(split.litter.organic, m - (fw + fd) * s.wood, &format!("{when}: litter"));
        for (name, part) in [("wood", split.wood), ("litter", split.litter), ("dead wood", split.dead_wood)] {
            near(part.mineral, s.mineral * part.organic / m, &format!("{when}: {name} mineral share"));
            near(part.energy, e * part.organic, &format!("{when}: {name} energy"));
        }

        assert!(flora.view().stand_at(site).is_none(), "{when}: the stand is gone");
        assert!(flora.fell_stand(s.id).is_none(), "{when}: a felled id fells nothing");
        let dheat = heat(&flora) - heat0;
        let after = stock(&flora);
        near(after[0], total0[0] - split.wood.organic, &format!("{when}: layer organic"));
        near(after[1], total0[1] - split.wood.mineral, &format!("{when}: layer mineral"));
        near(after[2] + dheat, total0[2] - split.wood.energy, &format!("{when}: layer energy"));

        let g = flora.view().ground_at(site).expect("the stump's ground").clone();
        near(g.dead_wood - g0.dead_wood, split.dead_wood.organic, &format!("{when}: stump dead wood"));
        near(g.dead_wood_mineral - g0.dead_wood_mineral, split.dead_wood.mineral, &format!("{when}: stump dead-wood mineral"));
        near(g.dead_wood_energy - g0.dead_wood_energy, split.dead_wood.energy, &format!("{when}: stump dead-wood energy"));
        near(g.litter - g0.litter, split.litter.organic, &format!("{when}: stump litter"));
        near(g.litter_mineral - g0.litter_mineral, split.litter.mineral, &format!("{when}: stump litter mineral"));
        near(g.litter_energy - g0.litter_energy + dheat, split.litter.energy, &format!("{when}: stump litter energy"));
        near(g.mineral, g0.mineral, &format!("{when}: the site's mineral pool"));

        let l = &flora.view().ledger;
        near3(colony_out(l), t3(split.wood), &format!("{when}: colony out is the wood"));
        assert_eq!(colony_in(l), [0.0; 3], "{when}: nothing returned");
        for (name, a, b) in [
            ("consumed", consumed(l), consumed(&l0)),
            ("removed", removed(l), removed(&l0)),
            ("deposited", deposited(l), deposited(&l0)),
            ("seeded", seeded(l), seeded(&l0)),
        ] {
            assert_eq!(a, b, "{when}: a fell moves no {name} flow");
        }
        closes(&flora, &when);
    }
}

// ------------------------------------------------------------------------ excavating

/// **An excavation takes the whole face and nothing else, and the dig then prunes nothing.**
/// [`populated`]'s face: the parcel holds the face's carrion, dead wood, mineral and both seed
/// banks exactly as they lay; the layer loses exactly the parcel's total and `colony_*_out`
/// books it, with no removed or consumed flow and no heat; the face has no stand, ground or
/// vine left; the neighbour's ground and stand are untouched. Then the face's cell is dug
/// out, the new floor is exposed, and a plant step books no `removed_*` for it.
/// Catches: carrion, film, a seed bank or the vine left behind (or dropped from the parcel
/// while it leaves the layer); a neighbour's stocks swept in; the vine booked as removed
/// rather than handed over; the prune booking the face a second time on the next tick.
#[test]
fn excavate_takes_the_whole_face_and_nothing_else_and_the_dig_then_prunes_nothing() {
    let (mut world, mut flora) = populated(SpoilSeeds::Vanish);
    let g = flora.view().ground_at(DIG).unwrap().clone();
    let next_ground = flora.view().ground_at(NEXT).unwrap().clone();
    let next_stands = flora.stands_at(NEXT).to_vec();
    assert_eq!(next_stands.len(), 1, "fixture: the neighbour's stand");
    let l0 = flora.view().ledger.clone();
    let (total0, heat0) = (stock(&flora), heat(&flora));

    let parcel = flora.excavate(DIG);

    assert_eq!(t3(parcel.carrion), [g.carrion, g.carrion_mineral, g.carrion_energy], "the carrion");
    assert_eq!(t3(parcel.dead_wood), [g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy], "the dead wood");
    assert_eq!(t3(parcel.film), [g.film, g.film_mineral, g.film_energy], "the film");
    assert_eq!(parcel.mineral, g.mineral, "the site's mineral pool");
    assert_eq!(parcel.seeds, g.seeds, "the stand seed bank");
    assert_eq!(parcel.vine_seeds, g.vine_seeds, "the vine seed bank");
    let total = t3(parcel.total(flora.config()));
    near3(stock(&flora), sub3(total0, total), "the layer loses exactly the parcel");
    assert_eq!(heat(&flora), heat0, "an excavation sheds no heat");
    let l = &flora.view().ledger;
    near3(colony_out(l), total, "colony out books the parcel");
    assert_eq!(removed(l), removed(&l0), "nothing on the face is booked removed");
    assert_eq!(consumed(l), consumed(&l0), "nothing on the face is booked consumed");
    assert!(flora.stands_at(DIG).is_empty(), "no stand left on the face");
    assert!(flora.view().ground_at(DIG).is_none(), "no ground left on the face");
    assert!(flora.view().cover.vines().iter().all(|v| v.root != DIG), "no vine left rooted");
    assert_eq!(flora.view().ground_at(NEXT), Some(&next_ground), "the neighbour's ground");
    assert_eq!(flora.stands_at(NEXT), &next_stands[..], "the neighbour's stand");
    closes(&flora, "after the excavation");

    world.apply(WorldCommand::SetMaterial { x: 2, y: 2, z: 2, material: Material::Air });
    flora.expose(&[Site { x: 2, y: 1, z: 2 }]);
    let removed_before = removed(&flora.view().ledger);
    flora.step(&mut world);
    assert_eq!(
        removed(&flora.view().ledger),
        removed_before,
        "the next plant step books nothing more for the dug face"
    );
    closes(&flora, "after the dig's plant step");
}

/// **An exposed face is bare and stays unprovisioned; an existing entry keeps its stocks.**
/// With `initial_mineral` 0.5 (explicit), an ordinary `deposit` on a never-seen face books
/// 0.5 of seeded mineral (the control: lazy provisioning is live). `expose` on a fresh face
/// and on a face already holding litter: the fresh one is exactly `Ground::new(site, 0)`, the
/// old one unchanged, and no stock or seeded flow moves. After three plant steps an ordinary
/// `deposit` on the exposed face still seeds no mineral.
/// Catches: `expose` giving the face `initial_mineral` (booked or not), overwriting an
/// existing entry's stocks, or an exposed entry lost so that a later landing provisions it.
#[test]
fn expose_gives_bare_entries_that_later_deposits_never_provision() {
    let mut world = plain(8);
    let mut flora = Flora::new(config(SpoilSeeds::Vanish));
    let litter = Deposit { kind: DepositKind::Litter, organic: 0.25, mineral: 0.015625, energy: 0.5 };
    let (fresh, old, control) = (Site { x: 6, y: 2, z: 6 }, Site { x: 4, y: 2, z: 4 }, Site { x: 6, y: 2, z: 1 });
    assert!(flora.deposit(old, litter));
    near(flora.view().ledger.seeded_mineral_in, 0.5, "control: a deposit on a new face provisions it");
    let old_ground = flora.view().ground_at(old).unwrap().clone();
    let (total0, seeded0) = (stock(&flora), seeded(&flora.view().ledger));

    flora.expose(&[fresh, old]);
    assert_eq!(flora.view().ground_at(fresh), Some(&Ground::new(fresh, 0.0)), "a bare entry");
    assert_eq!(flora.view().ground_at(old), Some(&old_ground), "an existing entry keeps its stocks");
    assert_eq!(stock(&flora), total0, "exposing moves no stock");
    assert_eq!(seeded(&flora.view().ledger), seeded0, "exposing seeds nothing");
    closes(&flora, "after expose");

    for _ in 0..3 {
        flora.step(&mut world);
    }
    let seeded1 = flora.view().ledger.seeded_mineral_in;
    assert!(flora.deposit(fresh, litter));
    assert_eq!(flora.view().ledger.seeded_mineral_in, seeded1, "the exposed face is never provisioned");
    assert!(flora.deposit(control, litter));
    near(flora.view().ledger.seeded_mineral_in, seeded1 + 0.5, "control: an unexposed face is");
    closes(&flora, "after the deposits");
}

// ------------------------------------------------------------------------- returning

/// **Each seed fate puts the banks where it says and books the rest; nothing else is lost.**
/// The populated face is excavated and returned to an exposed bare dump under each
/// `spoil_seeds`. In every mode `colony_*_in` = `colony_*_out` = the parcel's total, no
/// mineral is seeded, the dump's mineral pool is the dug face's, and the layer after the
/// return equals the layer before the excavation less (vanish only) the seed banks.
/// Ride: the dump's banks hold the parcel's seeds; nothing is removed. Rot: no bank, and the
/// dump's litter holds the seeds' organic matter and mineral beside the litter and film.
/// Vanish: no bank, and `removed_*_out` rises by exactly the seed banks.
/// Catches: a return through `deposit` or any path that creates mineral; seeds that vanish
/// silently (unbooked) or are booked out but kept; rot seeds that disappear instead of
/// becoming litter; a return that books `colony_*_in` short of what it set down.
#[test]
fn each_seed_fate_puts_the_banks_where_it_says_and_books_the_rest() {
    for fate in [SpoilSeeds::Ride, SpoilSeeds::Rot, SpoilSeeds::Vanish] {
        let when = format!("{fate:?}");
        let (_world, mut flora) = populated(fate);
        let dug = flora.view().ground_at(DIG).unwrap().clone();
        let (total0, heat0) = (stock(&flora), heat(&flora));
        let seeded0 = seeded(&flora.view().ledger);

        let parcel = flora.excavate(DIG);
        let total = t3(parcel.total(flora.config()));
        let seeds = parcel_seeds(&parcel, flora.config());
        assert!(seeds[0] > 0.0, "{when}: fixture: the parcel carries seed");
        flora.expose(&[DUMP]);
        let removed0 = removed(&flora.view().ledger);
        let litter_in = add3(t3(parcel.litter), t3(parcel.film));
        let banked = parcel.seeds.clone();
        let vine_banked = parcel.vine_seeds;
        flora.return_from_colony(DUMP, parcel).expect("an exposed dump accepts the parcel");

        let l = flora.view().ledger.clone();
        near3(colony_in(&l), total, &format!("{when}: colony in books the parcel"));
        near3(colony_out(&l), total, &format!("{when}: colony out is unchanged"));
        assert_eq!(seeded(&l), seeded0, "{when}: nothing seeded through the whole cycle");
        let g = flora.view().ground_at(DUMP).unwrap().clone();
        near(g.mineral, dug.mineral, &format!("{when}: the dump's mineral pool is the dug face's"));
        let vanished = if fate == SpoilSeeds::Vanish { seeds } else { [0.0; 3] };
        let after = stock(&flora);
        let dheat = heat(&flora) - heat0;
        near(after[0], total0[0] - vanished[0], &format!("{when}: organic before the dig and after the return"));
        near(after[1], total0[1] - vanished[1], &format!("{when}: mineral before the dig and after the return"));
        near(after[2] + dheat, total0[2] - vanished[2], &format!("{when}: energy before the dig and after the return"));
        near3(sub3(removed(&l), removed0), vanished, &format!("{when}: removed is exactly the vanished seed"));
        match fate {
            SpoilSeeds::Ride => {
                assert_eq!(g.seeds, banked, "{when}: the stand seed bank rides");
                assert_eq!(g.vine_seeds, vine_banked, "{when}: the vine seed bank rides");
                near(g.litter, litter_in[0], &format!("{when}: litter and film as litter"));
            }
            SpoilSeeds::Rot => {
                assert!(g.seeds.is_empty() && g.vine_seeds.is_none(), "{when}: no bank");
                near(g.litter, litter_in[0] + seeds[0], &format!("{when}: the seed rots into litter"));
                near(g.litter_mineral, litter_in[1] + seeds[1], &format!("{when}: with its mineral"));
            }
            SpoilSeeds::Vanish => {
                assert!(g.seeds.is_empty() && g.vine_seeds.is_none(), "{when}: no bank");
                near(g.litter, litter_in[0], &format!("{when}: litter and film as litter"));
            }
        }
        near(g.carrion, dug.carrion, &format!("{when}: the carrion lands as carrion"));
        near(g.dead_wood, dug.dead_wood, &format!("{when}: the dead wood lands as dead wood"));
        closes(&flora, &when);
    }
}

/// **Seeds that ride with spoil can sprout on the dump; vanished ones cannot.**
/// A bloomcrown bank (one whole seed, every bank checked each tick) is dug off a wet face at
/// noon and returned to a bare exposed dump; 30 plant steps later, under `ride` a stand has
/// come up on the dump, and under `vanish` none has. The books close in both.
/// Catches: a `ride` that books the seed without banking it where the bank's check finds
/// it. (Not a missing `schedule` alone: `excavate` clears the check wheel, which the next
/// step rebuilds from the ground.)
#[test]
fn seeds_that_ride_with_spoil_can_sprout_on_the_dump() {
    for fate in [SpoilSeeds::Ride, SpoilSeeds::Vanish] {
        let mut world = plain(8);
        let mut c = config(fate).drop_seeds_checked_each_tick().minimum_seeds();
        c.bloomcrown.clonal_share = 0.0;
        let e = c.bloomcrown.energy_density;
        let mut flora = Flora::new(c);
        assert!(flora.deposit_seeds(DIG, Species::Bloomcrown, 2.0, 0.0625, e * 2.0));
        let parcel = flora.excavate(DIG);
        world.apply(WorldCommand::SetMaterial { x: 2, y: 2, z: 2, material: Material::Air });
        flora.expose(&[Site { x: 2, y: 1, z: 2 }, DUMP]);
        flora.return_from_colony(DUMP, parcel).expect("an exposed dump");
        for _ in 0..30 {
            flora.step(&mut world);
        }
        let sprouted = !flora.stands_at(DUMP).is_empty();
        match fate {
            SpoilSeeds::Ride => assert!(sprouted, "ride: the seed sprouts on the dump"),
            _ => assert!(!sprouted, "vanish: nothing sprouts on the dump"),
        }
        closes(&flora, &format!("{fate:?}"));
    }
}

/// **A refused return changes nothing and hands the parcel back intact.**
/// Two refusals: a dump that was exposed and then itself excavated (no longer a face the
/// plants hold), and an exposed dump with a parcel holding a negative carrion stock. Each
/// gives back the very parcel it was offered and leaves the layer byte-identical (its saved
/// state). Then the intact parcel returns to a valid face and the books close.
/// Catches: a partial write before the refusal (the litter set down, then the carrion
/// refused), a refused parcel emptied or altered, an invalid stock accepted.
#[test]
fn a_refused_return_changes_nothing_and_hands_the_parcel_back() {
    let (_world, mut flora) = populated(SpoilSeeds::Ride);
    let parcel = flora.excavate(DIG);
    flora.expose(&[DUMP]);
    let empty = flora.excavate(DUMP);
    assert_eq!(empty, DugParcel::default(), "fixture: the exposed dump held nothing");

    let saved = snapshot::encode(&flora);
    let back = flora.return_from_colony(DUMP, parcel.clone()).expect_err("a face no longer held");
    assert_eq!(back, parcel, "the refused parcel comes back intact");
    assert_eq!(snapshot::encode(&flora), saved, "a refusal changes nothing");

    flora.expose(&[DUMP]);
    let saved = snapshot::encode(&flora);
    let mut bad = parcel.clone();
    bad.carrion.organic = -0.25;
    let back = flora.return_from_colony(DUMP, bad.clone()).expect_err("a negative stock");
    assert_eq!(back, bad, "the refused parcel comes back as it was offered");
    assert_eq!(snapshot::encode(&flora), saved, "a refusal changes nothing");

    let total = t3(parcel.total(flora.config()));
    flora.return_from_colony(DUMP, parcel).expect("the intact parcel on a held face");
    near3(colony_in(&flora.view().ledger), total, "the accepted return");
    closes(&flora, "after the accepted return");
}

/// **Repeated dig-and-dump cycles on a stepping world conserve and close.**
/// The populated face is dug and dumped, then the dump is dug and dumped back onto the
/// first hole's floor, three times, with five plant steps between each move, under each
/// seed fate. After every return `colony_*_in` equals `colony_*_out` less nothing (every
/// excavated parcel was returned), no mineral was seeded at any point (every new face was
/// exposed), and the books close after every step.
/// Catches: drift that one cycle hides (a fraction of a pool lost or created per round
/// trip), lazy provisioning reaching a dumped or dug face, a prune booking a face that the
/// colony already took.
#[test]
fn repeated_dig_and_dump_cycles_conserve_and_close() {
    for fate in [SpoilSeeds::Ride, SpoilSeeds::Rot, SpoilSeeds::Vanish] {
        let (mut world, mut flora) = populated(fate);
        // Only the colony's matter moves between the two faces: the vaulttree and vine go
        // into the first parcel, and the neighbour is taken out of the fixture.
        let _ = flora.excavate(NEXT);
        let l0 = flora.view().ledger.clone();
        let seeded0 = l0.seeded_mineral_in;
        let mut from = DIG;
        let mut to = DUMP;
        for round in 0..3 {
            let when = format!("{fate:?} round {round}");
            let parcel = flora.excavate(from);
            // Dig the face's cell; the floor below becomes a new face.
            world.apply(WorldCommand::SetMaterial {
                x: i64::from(from.x),
                y: from.y,
                z: from.z,
                material: Material::Air,
            });
            let floor = Site { y: from.y - 1, ..from };
            flora.expose(&[floor, to]);
            for _ in 0..5 {
                flora.step(&mut world);
                closes(&flora, &format!("{when}: carrying"));
            }
            flora.return_from_colony(to, parcel).expect("an exposed dump");
            let l = &flora.view().ledger;
            near3(
                sub3(colony_in(l), colony_in(&l0)),
                sub3(colony_out(l), colony_out(&l0)),
                &format!("{when}: every parcel taken came back"),
            );
            assert_eq!(l.seeded_mineral_in, seeded0, "{when}: no mineral seeded");
            for _ in 0..5 {
                flora.step(&mut world);
                closes(&flora, &format!("{when}: after the dump"));
            }
            assert_eq!(flora.view().ledger.seeded_mineral_in, seeded0, "{when}: no mineral seeded later");
            (from, to) = (to, floor);
        }
    }
}

// -------------------------------------------------------------------------- saving

/// **A save between excavate and return keeps the colony's books, and 44 is refused.**
/// The layer is saved and loaded while the colony holds a parcel, and the parcel itself
/// round-trips through the state codec (the colony will save it). The loaded layer's
/// `colony_*_out` is the parcel's total; returning the loaded parcel to the loaded layer
/// balances `colony_*_in` against it and closes. A save of the previous schema is refused.
/// Catches: the colony flows not saved (the books open after a load), a parcel that does not
/// survive serialisation, a build still reading the previous schema's saves.
#[test]
fn a_save_mid_parcel_keeps_the_colony_books_and_the_previous_schema_is_refused() {
    let (_world, mut flora) = populated(SpoilSeeds::Rot);
    let parcel = flora.excavate(DIG);
    let total = t3(parcel.total(flora.config()));
    let bytes = snapshot::encode(&flora);
    let mut loaded = snapshot::decode(&bytes).expect("its own save");
    let held: DugParcel = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&parcel)).unwrap();
    assert_eq!(held, parcel, "the parcel survives serialisation");
    near3(colony_out(&loaded.view().ledger), total, "the loaded layer remembers what it handed over");
    closes(&loaded, "after the load");
    loaded.expose(&[DUMP]);
    loaded.return_from_colony(DUMP, held).expect("an exposed dump");
    near3(colony_in(&loaded.view().ledger), total, "the return after the load");
    closes(&loaded, "after the return");

    let old = cubarium_voxel::statecodec::retag(&bytes, snapshot::SCHEMA - 1).expect("a named envelope");
    let err = format!("{:#}", snapshot::decode(&old).expect_err("an older schema's save is refused"));
    assert!(err.contains(&format!("schema {}", snapshot::SCHEMA - 1)), "{err}");
}
