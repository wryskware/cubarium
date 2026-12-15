//! Independent requirements from brief-dirt-pile.md: covered storage excludes water and
//! plants, preserves the carried AND covered life, and gives dirt back quickly. Dumps are
//! ordinary soil. These small fixtures set their own geometry and work times (game seconds).

use colony::{
    Held, Request, Stock,
    jobs::dig,
    plan::{self, PlanTarget},
};
use cubarium_voxel::{Command, Config, Material, MaterialProps, Materials, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, SpoilSeeds};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At, staged::Residuals};

const V: f64 = 0.125;
const FLOOR: u32 = 3;

fn fixture(cols: u32, rise: f64, max: u32) -> Sim {
    let mut world = World::empty(Config {
        width: 32,
        depth: 24,
        height: 12,
        voxel_m: V,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        materials: Materials { dirt_pile: MaterialProps::NONE, ..Materials::DEFAULT },
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0,
        ..Config::default()
    });
    for z in 0..24 {
        for x in 0..32 {
            for y in 0..=FLOOR {
                world.apply(Command::SetMaterial { x, y, z, material: if y == FLOOR { Material::Soil } else { Material::Bedrock } });
            }
        }
    }
    let mut fc = FaunaConfig::default();
    let s = &mut fc.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.dig.dig_soil_s = 30.0;
    s.dig.dump_s = 0.05;
    s.dig.build_s = 0.05;
    s.dig.load_cells = 16;
    s.pile.footprint_m = f64::from(cols) * V;
    s.pile.rise = rise;
    s.pile.max_piles = max;
    s.pile.take_s = 0.1;
    s.pile.search_m = 1.0;
    s.pile.gap_m = 0.0;
    s.pile.retry_s = 0.05;
    s.wood_meat.scavenge_radius_m = 0.0;
    let flora = Flora::new(FloraConfig { initial_mineral: 0.0, spoil_seeds: SpoilSeeds::Ride, ..FloraConfig::default() });
    let mut sim = Sim::new(world, flora, Fauna::new(fc), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    colony::install(sim.fauna_mut()).unwrap();
    sim
}

fn material(sim: &Sim, [x, y, z]: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(x), y, z)
}

fn point([x, y, z]: [u32; 3]) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(y + 1) * V, (f64::from(z) + 0.5) * V]
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "water, flora, fauna and colony books: {r:?}");
}

fn grant(sim: &mut Sim, n: u32) -> Held {
    let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    state.ledger.cells_granted_in[Material::Soil as usize] += u64::from(n);
    Held { id: state.ids.take(), stock: Stock::cells(Material::Soil, n) }
}

fn op(sim: &mut Sim, request: Request, stock: Option<Held>) -> colony::Outcome {
    let cell = match request {
        Request::Dump { cell } | Request::Dig { cell } => cell,
        _ => panic!("fixture op"),
    };
    let id = dig::request_op(sim.fauna_mut(), request, stock, point(cell)).unwrap();
    for _ in 0..8 {
        sim.step();
        if let Some(receipt) = colony::state(sim.fauna()).receipts.0.get(&id) {
            return receipt.outcome.clone();
        }
    }
    panic!("op did not settle in eight ticks");
}

fn dump(sim: &mut Sim, cell: [u32; 3], held: Held) {
    assert!(matches!(op(sim, Request::Dump { cell }, Some(held)), colony::Outcome::Committed(_)));
}

fn place(sim: &mut Sim, x: u32, z: u32) -> colony::pile::Pile {
    let id = sim.with_layers_mut(|w, _, f| colony::pile::place_at(f, &w.view(), x, z)).unwrap();
    colony::state(sim.fauna()).piles.get(id).unwrap().clone()
}

fn store(sim: &mut Sim, x: u32, z: u32) {
    colony::place_store(sim.fauna_mut(), point([x, FLOOR, z]), V, 1.0).unwrap();
}

fn stocked(sim: &Sim, p: &colony::pile::Pile) -> Vec<Held> {
    colony::state(sim.fauna()).buildings.get(p.building).unwrap().cells.iter().filter_map(|c| c.stock.clone()).collect()
}

fn loose(sim: &mut Sim) -> Held {
    let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    assert_eq!(state.items.0.len(), 1, "one returned parcel");
    state.items.0.remove(0).stock
}

#[test]
fn dumped_soil_wets_and_accepts_plants_while_piled_soil_is_sealed() {
    let mut sim = fixture(1, 0.0, 1);
    let p = place(&mut sim, 10, 10);
    let dumped = [15, FLOOR + 1, 10];
    dig::designate_dump(sim.fauna_mut(), vec![dumped]).unwrap();
    for cell in [p.origin, dumped] {
        let held = grant(&mut sim, 1);
        dump(&mut sim, cell, held);
    }
    assert_eq!(material(&sim, dumped), Material::Soil, "Dump stays uncovered");
    assert_eq!(material(&sim, p.origin), Material::DirtPile);
    for (cell, allowed) in [(p.origin, false), (dumped, true)] {
        let [x, y, z] = cell;
        let site = Site { x, y, z };
        let view = sim.world().view();
        for species in Species::ALL {
            let gates = cubarium_voxel_flora::establishment_gates(&view, site, sim.flora().config().species(species));
            assert_eq!(gates.ground_ok, allowed, "{species:?} at {cell:?}");
        }
        for dir in [FaceDir::PosX, FaceDir::NegX, FaceDir::PosZ, FaceDir::NegZ] {
            assert_eq!(cubarium_voxel_flora::face_eligible(&view, Face::new(x, y, z, dir)), allowed);
        }
        // A flooded neighbour AND water on top exercise lateral contact and infiltration.
        sim.with_layers_mut(|w, _, _| {
            for (wx, wy) in [(x, y + 1), (x + 1, y)] {
                w.apply(Command::AddWater { x: i64::from(wx), y: wy, z, volume_m3: 0.5 * V.powi(3) });
            }
        });
    }
    let mut soil_wet = false;
    for _ in 0..40 {
        sim.step();
        let view = sim.world().view();
        assert_eq!(view.pore_water_m3(10, FLOOR + 1, 10), 0.0, "water entered the cover");
        soil_wet |= view.pore_water_m3(15, FLOOR + 1, 10) > 0.0;
    }
    assert!(soil_wet, "positive control: dumped soil must actually soak");
    closes(&sim);
}

fn add_life(sim: &mut Sim, [x, y, z]: [u32; 3], organic: f64) {
    let at = Site { x, y, z };
    assert!(sim.flora_mut().deposit(at, Deposit { kind: DepositKind::Carrion, organic, mineral: organic / 8.0, energy: organic * 4.0 }));
    assert!(sim.flora_mut().deposit_seeds(at, Species::Bloomcrown, organic / 4.0, organic / 32.0, organic));
}

fn reload(sim: &Sim, fauna: &[u8]) -> Sim {
    let world = World::load(&sim.world().save()).unwrap();
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).unwrap();
    Sim::new(world, flora, cubarium_voxel_sim::saved::decode_fauna(fauna).unwrap(), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

#[test]
fn carried_and_covered_life_stay_dormant_through_save_take_and_fill() {
    let mut sim = fixture(1, 0.0, 1);
    let p = place(&mut sim, 10, 10);
    let source = [15, FLOOR, 10];
    add_life(&mut sim, source, 0.5);
    add_life(&mut sim, [10, FLOOR, 10], 0.75);
    assert!(matches!(op(&mut sim, Request::Dig { cell: source }, None), colony::Outcome::Committed(_)));
    let carried = loose(&mut sim);
    let carried_mass = carried.stock.taken(sim.flora().config());
    dump(&mut sim, p.origin, carried);
    closes(&sim);
    let before = stocked(&sim, &p);
    assert_eq!(before.len(), 1);
    let all = before[0].stock.taken(sim.flora().config());
    assert!(all.organic > carried_mass.organic && all.mineral > carried_mass.mineral, "the covered face's life must join the carried parcel");
    sim = reload(&sim, &sim.fauna().save());
    assert_eq!(stocked(&sim, &p), before, "named save retains all embodied stock");
    for _ in 0..20 {
        sim.step();
    }
    assert_eq!(stocked(&sim, &p), before, "covered biological stock stays dormant");
    closes(&sim);
    assert!(matches!(op(&mut sim, Request::Dig { cell: p.origin }, None), colony::Outcome::Committed(_)));
    assert!(stocked(&sim, &p).is_empty());
    closes(&sim);
    let returned = loose(&mut sim);
    assert_eq!(returned.stock, before[0].stock, "taking returns both faces' life exactly once");
    let fill = [18, FLOOR + 1, 10];
    sim.with_layers_mut(|w, _, f| plan::set(f, &w.view(), &[fill], PlanTarget::Soil, None)).unwrap();
    dump(&mut sim, fill, returned);
    assert_eq!(material(&sim, fill), Material::Soil);
    let ground = sim.flora().view().ground_at(Site { x: fill[0], y: fill[1], z: fill[2] }).unwrap().clone();
    assert!(ground.carrion > 0.0 && ground.seeds.iter().any(|s| s.organic > 0.0), "life returns to uncovered soil");
    closes(&sim);
}

#[test]
fn external_removal_returns_embodied_stock_once() {
    external_removal(true);
}

#[test]
fn external_removal_with_no_colonists_still_returns_stock() {
    external_removal(false);
}

fn external_removal(inhabited: bool) {
    let mut sim = fixture(1, 0.0, 1);
    if inhabited {
        sim.spawn_colonist(At::Face { x: 25, y: FLOOR, z: 20 }, 0.0).unwrap();
    }
    let p = place(&mut sim, 10, 10);
    add_life(&mut sim, [10, FLOOR, 10], 0.5);
    let h = grant(&mut sim, 1);
    dump(&mut sim, p.origin, h);
    let expected = stocked(&sim, &p)[0].stock.clone();
    sim.with_layers_mut(|w, _, _| {
        w.apply(Command::SetMaterial { x: 10, y: FLOOR + 1, z: 10, material: Material::Air });
    });
    for _ in 0..8 {
        sim.step();
    }
    assert!(stocked(&sim, &p).is_empty());
    let state = colony::state(sim.fauna());
    assert_eq!(state.items.0.len(), 1);
    assert_eq!(state.items.0[0].stock.stock, expected);
    assert_eq!(state.ledger.cells_unbuilt[Material::DirtPile as usize], 1, "reconciliation is idempotent");
    closes(&sim);
}

#[test]
fn placement_refuses_water_plans_blueprints_and_uneven_ground() {
    for obstruction in ["water", "plan", "blueprint", "uneven"] {
        let mut sim = fixture(3, 1.0, 1);
        match obstruction {
            "water" => sim.with_layers_mut(|w, _, _| {
                w.apply(Command::AddWater { x: 10, y: FLOOR + 1, z: 10, volume_m3: V.powi(3) / 2.0 });
            }),
            "plan" => {
                sim.with_layers_mut(|w, _, f| plan::set(f, &w.view(), &[[10, FLOOR + 1, 10]], PlanTarget::Soil, None)).unwrap();
            }
            "blueprint" => {
                sim.with_layers_mut(|w, _, f| {
                    let bp = colony::blueprints::plan(f.config(), colony::BuildingKind::Store, [10, FLOOR, 10], &w.view());
                    colony::blueprints::place(f, bp)
                })
                .unwrap();
            }
            "uneven" => sim.with_layers_mut(|w, _, _| {
                w.apply(Command::SetMaterial { x: 10, y: FLOOR + 1, z: 10, material: Material::Soil });
            }),
            _ => unreachable!(),
        }
        assert!(sim.with_layers_mut(|w, _, f| colony::pile::place_at(f, &w.view(), 10, 10)).is_err(), "pile overlaps {obstruction}");
        assert!(colony::state(sim.fauna()).piles.list.is_empty());
        place(&mut sim, 22, 16); // Positive control: another clear footprint is usable.
    }
}

#[test]
fn unsupported_heap_cell_is_rejected_without_consuming_spoil() {
    let mut sim = fixture(3, 1.0, 1);
    place(&mut sim, 10, 10);
    let floating = [10, FLOOR + 2, 10];
    let held = grant(&mut sim, 1);
    assert!(!matches!(op(&mut sim, Request::Dump { cell: floating }, Some(held)), colony::Outcome::Committed(_)));
    assert_eq!(material(&sim, floating), Material::Air);
    closes(&sim);
    assert_eq!(loose(&mut sim).stock.cell_count(), Some((Material::Soil, 1)), "rejected load returned");
}

fn spare(sim: &mut Sim) {
    let h = grant(sim, 1);
    sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>().put_loose(h, point([20, FLOOR, 16]));
}

#[test]
fn automatic_piles_wait_for_spare_dirt_and_stop_at_the_cap() {
    let mut sim = fixture(1, 0.0, 2);
    sim.spawn_colonist(At::Face { x: 25, y: FLOOR, z: 20 }, 0.0).unwrap();
    store(&mut sim, 8, 8);
    sim.step();
    assert!(colony::state(sim.fauna()).piles.list.is_empty());
    for wanted in 1..=2 {
        spare(&mut sim);
        sim.step();
        let state = colony::state(sim.fauna());
        assert_eq!(state.piles.list.len(), wanted);
        let p = state.piles.list.last().unwrap().clone();
        if wanted == 1 {
            let distance = ((f64::from(p.origin[0]) - 8.0).powi(2) + (f64::from(p.origin[2]) - 8.0).powi(2)).sqrt() * V;
            assert!(distance <= sim.fauna().config().settlement.pile.search_m);
        }
        let h = loose(&mut sim);
        dump(&mut sim, p.origin, h);
    }
    spare(&mut sim);
    for _ in 0..4 {
        sim.step();
    }
    assert_eq!(colony::state(sim.fauna()).piles.list.len(), 2, "max_piles is a cap, even when full");
    assert_eq!(colony::state(sim.fauna()).items.0.len(), 1, "overflow stays loose");
    closes(&sim);
}

#[test]
fn save_without_pile_fields_loads_then_places_its_first_pile() {
    use ciborium::value::Value;
    use cubarium_voxel::statecodec::{decode_prefix, encode};
    let mut sim = fixture(1, 0.0, 1);
    store(&mut sim, 8, 8);
    sim.spawn_colonist(At::Face { x: 25, y: FLOOR, z: 20 }, 0.0).unwrap();
    let core = sim.fauna().save_core_only();
    let full = sim.fauna().save();
    let mut extensions = cubarium_voxel_fauna::read_trailer(&full[core.len()..]).unwrap();
    let blob = &mut extensions.iter_mut().find(|(name, _)| name == colony::SAVE_NAME).unwrap().1;
    let (mut document, rest): (Value, &[u8]) = decode_prefix(blob).unwrap();
    assert!(rest.is_empty());
    let Value::Map(ref mut entries) = document else { panic!("named colony save") };
    let n = entries.len();
    entries.retain(|(key, _)| key.as_text() != Some("piles"));
    assert_eq!(entries.len() + 1, n, "actually removed the new state field");
    *blob = encode(&document);
    let (mut core_document, rest): (Value, &[u8]) = decode_prefix(&core).unwrap();
    assert!(rest.is_empty());
    let Value::Map(ref mut envelope) = core_document else { panic!("named fauna envelope") };
    let config = &mut envelope.iter_mut().find(|(k, _)| k.as_text() == Some("config")).unwrap().1;
    // The config is a named document too; remove the whole newly introduced knob table.
    let Value::Bytes(config_bytes) = config else { panic!("embedded config document") };
    let mut config_document: Value = ciborium::from_reader(config_bytes.as_slice()).unwrap();
    let Value::Map(ref mut config_fields) = config_document else { panic!("config document") };
    let settlement = &mut config_fields.iter_mut().find(|(k, _)| k.as_text() == Some("settlement")).unwrap().1;
    let Value::Map(settlement) = settlement else { panic!("settlement table") };
    let n = settlement.len();
    settlement.retain(|(key, _)| key.as_text() != Some("pile"));
    assert_eq!(settlement.len() + 1, n, "actually removed the new knob table");
    let mut config_bytes = Vec::new();
    ciborium::into_writer(&config_document, &mut config_bytes).unwrap();
    *config = Value::Bytes(config_bytes);
    let mut bytes = encode(&core_document);
    bytes.extend(cubarium_voxel_fauna::trailer(&extensions));
    let mut loaded = reload(&sim, &bytes);
    assert!(colony::state(loaded.fauna()).piles.list.is_empty());
    // Loading missing knobs may use any future defaults. Test subsequent placement with our
    // explicit fixture knobs, so no particular default shape, cap or search radius is pinned.
    let mut config = loaded.fauna().config().clone();
    config.settlement.pile = sim.fauna().config().settlement.pile;
    loaded.fauna_mut().replace_config(config).unwrap();
    spare(&mut loaded);
    loaded.step();
    assert_eq!(colony::state(loaded.fauna()).piles.list.len(), 1, "old save can create its first pile");
    closes(&loaded);
}

#[test]
fn a_builder_uses_the_stocked_pile_with_the_short_take_clock() {
    let mut sim = fixture(1, 0.0, 1);
    let p = place(&mut sim, 10, 10);
    let h = grant(&mut sim, 1);
    dump(&mut sim, p.origin, h);
    let id = sim.spawn_colonist(At::Face { x: 13, y: FLOOR, z: 10 }, 0.0).unwrap();
    let fill = [16, FLOOR + 1, 10];
    sim.with_layers_mut(|w, _, f| plan::set(f, &w.view(), &[fill], PlanTarget::Soil, None)).unwrap();
    let far_dig = [25, FLOOR, 18];
    dig::designate_dig(sim.fauna_mut(), vec![far_dig]).unwrap();
    let take_ticks = (sim.fauna().config().settlement.pile.take_s * f64::from(TICK_HZ)).ceil() as usize;
    let mut working_ticks = 0;
    let mut visited = false;
    for _ in 0..240 {
        sim.step();
        if let Some((_, job, _, _)) = colony::colonist(sim.fauna(), id) {
            if matches!(job.dest, Some(colony::Dest::Pile(_))) {
                visited = true;
                working_ticks += usize::from(job.phase == colony::Phase::Work);
            }
        }
        if material(&sim, fill) == Material::Soil {
            break;
        }
    }
    assert!(visited, "builder chose a reachable stocked pile");
    assert_eq!(material(&sim, fill), Material::Soil, "pile supplied the planned fill");
    assert_eq!(material(&sim, far_dig), Material::Soil, "no fresh digging needed");
    assert!(stocked(&sim, &p).is_empty());
    assert!(working_ticks <= take_ticks + 1, "taking used {working_ticks} ticks, budget {take_ticks}");
    closes(&sim);
}

#[test]
fn one_spare_cell_obeys_fill_then_dump_then_pile_priority() {
    // Only one spare cell: delivering to the wrong destination cannot hide behind a later
    // delivery that happens to fill every destination as well.
    for first in ["fill", "dump", "pile"] {
        let mut sim = fixture(1, 0.0, 1);
        let p = place(&mut sim, 12, 12);
        let fill = [13, FLOOR + 1, 8];
        let dump_cell = [13, FLOOR + 1, 10];
        if first == "fill" {
            sim.with_layers_mut(|w, _, f| plan::set(f, &w.view(), &[fill], PlanTarget::Soil, None)).unwrap();
        }
        if first != "pile" {
            dig::designate_dump(sim.fauna_mut(), vec![dump_cell]).unwrap();
        }
        sim.spawn_colonist(At::Face { x: 9, y: FLOOR, z: 10 }, 0.0).unwrap();
        let h = grant(&mut sim, 1);
        sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>().put_loose(h, point([10, FLOOR, 10]));
        let expected = match first {
            "fill" => fill,
            "dump" => dump_cell,
            _ => p.origin,
        };
        for _ in 0..240 {
            sim.step();
            for c in [fill, dump_cell, p.origin] {
                if c != expected {
                    assert_eq!(material(&sim, c), Material::Air, "{first} has room; dirt wrongly delivered to {c:?}");
                }
            }
            if material(&sim, expected).is_solid() {
                break;
            }
        }
        assert_eq!(material(&sim, expected), if first == "pile" { Material::DirtPile } else { Material::Soil }, "{first} never received its spare cell");
        assert!(colony::state(sim.fauna()).items.0.is_empty(), "no loose fallback while destination has room");
        closes(&sim);
    }
}

#[test]
fn deliveries_build_a_supported_bottom_first_heap_and_leave_overflow_loose() {
    let mut sim = fixture(3, 1.0, 1);
    let p = place(&mut sim, 12, 12);
    sim.spawn_colonist(At::Face { x: 6, y: FLOOR, z: 12 }, 0.0).unwrap();
    // Hand-worked 3 x 3 footprint at rise 1: nine cells at the bottom, one central top.
    // One extra cell must remain loose. Do not obtain this expectation from Pile::heap.
    let h = grant(&mut sim, 11);
    sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>().put_loose(h, point([7, FLOOR, 12]));
    let mut saw_central_first = false;
    for _ in 0..400 {
        sim.step();
        let state = colony::state(sim.fauna());
        let cells = &state.buildings.get(p.building).unwrap().cells;
        let bottom = cells.iter().filter(|c| c.cell[1] == FLOOR + 1).count();
        if cells.len() == 1 {
            assert_eq!(cells[0].cell, [12, FLOOR + 1, 12], "first delivery goes to the centre");
            saw_central_first = true;
        }
        for sc in cells {
            let [x, y, z] = sc.cell;
            assert!((11..=13).contains(&x) && (11..=13).contains(&z), "outside footprint: {:?}", sc.cell);
            assert!(y == FLOOR + 1 || (y == FLOOR + 2 && x == 12 && z == 12), "outside slope: {:?}", sc.cell);
            assert!(material(&sim, [x, y - 1, z]).is_solid(), "floating cell: {:?}", sc.cell);
            if y == FLOOR + 2 {
                assert_eq!(bottom, 9, "top before bottom is full");
            }
        }
        if cells.len() == 10 && state.items.0.iter().any(|i| i.stock.stock.cell_count() == Some((Material::Soil, 1))) {
            break;
        }
    }
    assert!(saw_central_first);
    assert_eq!(stocked(&sim, &p).len(), 10, "fills its hand-worked capacity");
    let loose_cells: u32 =
        colony::state(sim.fauna()).items.0.iter().filter_map(|i| i.stock.stock.cell_count()).filter(|(m, _)| *m == Material::Soil).map(|(_, n)| n).sum();
    assert_eq!(loose_cells, 1, "one excess cell is set down, never overfills the heap");
    closes(&sim);
}
