//! **GC-PERF: the field's faster paths equal the plain ones** — the implementer's tests (an
//! independent pass follows). Each optimised path is checked against the plain computation it
//! replaced, written out here, on small fixtures: the laws, not numbers from a run.
//!
//! - A slice's filed members (slots carried in the filing) are exactly the slice's records in
//!   key order, each slot holding its key, after any mix of insertions and swap-removals: the
//!   plain answer is a filter of the whole field in key order.
//! - The field's drink wants read on the workers in one pass are, bit for bit, the serial
//!   two-pass reads they replaced.
//! - A ground walk galloping from the last slot finds the slot (and makes the entry) a
//!   whole-list search does.
//! - A credit through stale slot hints credits exactly the stocks a lookup does.
//! - A sliced field world steps to the same bits on one worker and on several.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, VoxelView, World};

use super::{FieldRead, GroundCover, SeedDensity, credit, drink_wants, ground_slot, ground_slot_from, sync_access};
use crate::spread::{Active, SliceMap};
use crate::{Command, Flora, FloraConfig, Ground, Site, Species};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;
const COVERS: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];
const W: u32 = 16;
const D: u32 = 12;

/// A small deterministic generator for the properties' random cases (not the sim's).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn plain_world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 6,
        depth: D,
        voxel_m: 1.0,
        seed: 23,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let wp = Materials::DEFAULT.wilting_point(Material::Soil);
    let pore = wp + 0.7 * (Materials::DEFAULT.field_capacity(Material::Soil) - wp);
    let want = pore * Materials::DEFAULT.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: want });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The field on, sliced `slices` ways in tiles of 4 on a clock of 8, its covers funding
/// packages, sending runners and seeding.
fn field_config(slices: u32) -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: true,
        groundcover_cover_min: 0.05,
        groundcover_founder_cover: 1.0,
        step_every: 8,
        plant_slices: slices,
        plant_slice_tile: 4,
        ..FloraConfig::default()
    };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.burr_pickup = 0.0;
        sc.propagule_rate = 0.5;
        sc.clonal_share = 0.5;
        sc.runner_reach = 2;
        sc.seed_attrition_per_s = 0.05;
        sc.seed_max_age_s = 20.0;
    }
    c.seed_check_s = cubarium_voxel::DT;
    c
}

/// Turf and pad on two faces in three of the plain world's top soil.
fn founded(c: FloraConfig, world: &World) -> Flora {
    let mut flora = Flora::new(c);
    for z in 0..D {
        for x in 0..W {
            if (x + 2 * z) % 3 == 0 {
                continue;
            }
            let species = if (x + z) % 2 == 0 { TURF } else { PAD };
            let wood = flora.config.species(species).wood_max;
            assert!(flora.apply(world, Command::SeedOnFace { site: Site { x, y: 2, z }, species, wood }), "fixture");
        }
    }
    flora
}

// ------------------------------------------------------------------ the slice filing

/// The plain members of `act`: every record of the field in key order whose column `act`
/// steps, read off the whole field.
fn plain_cells(field: &GroundCover, act: &Active) -> Vec<Site> {
    field.sorted().map(|c| c.site).filter(|&s| act.has(s)).collect()
}

fn plain_seeds(field: &GroundCover, act: &Active) -> Vec<(Site, Species)> {
    field.seeds_sorted().map(|d| (d.site, d.species)).filter(|k| act.has(k.0)).collect()
}

/// Property: after any mix of new cells and seed entries and swap-removals, before and after
/// the field is filed by a map, each slice's members are exactly its records in key order and
/// each member slot holds its record.
#[test]
fn a_slices_filed_members_are_its_records_in_key_order() {
    let wrap = plain_world().config().wrap();
    for case in 1..=24u64 {
        let mut g = Gen(case.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let slices = 2 + g.below(5) as u32;
        let tile = [0, 1, 3, 4][g.below(4) as usize];
        let map = SliceMap::new(slices, tile, wrap);
        let acts: Vec<Active> = (0..slices).map(|k| Active::slice(map.clone(), k)).collect();
        let mut field = GroundCover::default();
        let site = |g: &mut Gen| Site { x: g.below(u64::from(W)) as u32, y: 1 + g.below(3) as u32, z: g.below(u64::from(D)) as u32 };
        for op in 0..400 {
            if op == 60 {
                for act in &acts {
                    field.prepare(act);
                }
            }
            match g.below(4) {
                0 | 1 => {
                    let s = site(&mut g);
                    field.entry(s);
                }
                2 => {
                    let s = site(&mut g);
                    let species = COVERS[g.below(3) as usize];
                    if field.seed_slot(s, species).is_none() {
                        field.push_seed(SeedDensity { site: s, species, organic: 1.0, mineral: 0.1 });
                    }
                }
                _ => {
                    // Take out an existing record, cell or seed, chosen from the field.
                    if g.below(2) == 0 && field.len() > 0 {
                        let at = field.cells()[g.below(field.len() as u64) as usize].site;
                        assert!(field.take(at).is_some());
                    } else if !field.seeds().is_empty() {
                        let d = field.seeds()[g.below(field.seeds().len() as u64) as usize];
                        assert!(field.take_seed(d.site, d.species).is_some());
                    }
                }
            }
            for act in &acts {
                let got: Vec<Site> = field.members(act).iter().map(|&i| field.cells()[i as usize].site).collect();
                assert_eq!(got, plain_cells(&field, act), "case {case} op {op}: cells of slice {}", act.index());
                let got: Vec<(Site, Species)> =
                    field.seed_members(act).iter().map(|&i| (field.seeds()[i as usize].site, field.seeds()[i as usize].species)).collect();
                assert_eq!(got, plain_seeds(&field, act), "case {case} op {op}: seeds of slice {}", act.index());
            }
        }
    }
}

// ------------------------------------------------------------------ the drink's reads

/// The field's drink wants as they were read before GC-PERF: one worker, each stock's root
/// cells read twice (once for its reads and drinkable total, once for its shares).
#[allow(clippy::too_many_arguments)]
fn plain_drink_wants(
    config: &FloraConfig,
    field: &GroundCover,
    mine: &[u32],
    areas: &[f64],
    view: &VoxelView<'_>,
    wants: &mut Vec<(u32, u32, f64)>,
    ids: &mut Vec<(Site, Species)>,
    dt: f64,
) -> Vec<FieldRead> {
    let mats = &view.config.materials;
    let m = Material::Soil;
    let (wp, cap) = (mats.wilting_point(m), mats.pore_capacity(m));
    let volume = view.config.voxel_volume();
    let air = config.transpiration_scale_of(view);
    let mut reads = Vec::new();
    let mut k = 0usize;
    for &slot in mine {
        let cell = &field.cells[slot as usize];
        for s in &cell.stocks {
            let sc = config.species(s.species);
            let entries = &field.access.stocks.get(&(cell.site, s.species)).expect("a synced stock").entries;
            let (mut water, mut band, mut sat, mut stock) = (0.0, 0.0, 0.0, 0.0);
            for &(v, w) in entries {
                let pore = view.pore(v as usize);
                water += w * crate::step::available_water(mats, m, pore);
                band += w;
                if pore >= sc.saturated_pore {
                    sat += w;
                }
                stock += w * (pore - wp).max(0.0) * cap * volume;
            }
            let mean = (band > 0.0).then(|| water / band);
            let available = sc.damp_available(mean, 0.0);
            let mut read = FieldRead {
                available: available.unwrap_or(0.0),
                moisture: available.map_or(0.0, |a| sc.moisture_at(a)),
                saturated: if band > 0.0 { sat / band } else { 0.0 },
            };
            if sc.water_depth_min_m > 0.0 && crate::step::standing_water_beside(view, cell.site) < sc.water_depth_min_m {
                read.moisture = 0.0;
            }
            let dt = field.excused.dt(cell.site, s.species, dt);
            let demand = (sc.transpiration_m_per_s * areas[k] * read.moisture * air * dt).max(0.0);
            if demand > 0.0 && stock > 0.0 {
                for &(v, w) in entries {
                    let d = w * (view.pore(v as usize) - wp).max(0.0) * cap * volume;
                    let share = demand * d / stock;
                    if share > 0.0 {
                        wants.push((v, k as u32, share));
                    }
                }
            }
            ids.push((cell.site, s.species));
            reads.push(read);
            k += 1;
        }
    }
    reads
}

fn read_bits(r: &FieldRead) -> [u64; 3] {
    [r.moisture.to_bits(), r.available.to_bits(), r.saturated.to_bits()]
}

/// The workers' one-pass reads equal the plain serial two-pass reads to the bit, on one
/// worker and on four (chunks of two cells, so the split really splits), and every stock
/// asks for some water (the fixture is not vacuous).
#[test]
fn the_field_drink_read_on_workers_is_the_plain_read() {
    let world = plain_world();
    let mut flora = founded(field_config(1), &world);
    let (_, areas) = flora.transpiring_ground_m2(world.config());
    let view = world.view();
    let mine = flora.field.members(&Active::all());
    let dt = 8.0 * cubarium_voxel::DT;
    let Flora { config, field, .. } = &mut flora;
    sync_access(config, field, &view, &mine, 1);
    let (mut pw, mut pi) = (Vec::new(), Vec::new());
    let plain = plain_drink_wants(config, field, &mine, &areas, &view, &mut pw, &mut pi, dt);
    assert!(plain.len() > 50 && pw.len() > plain.len(), "the fixture drinks: {} stocks, {} wants", plain.len(), pw.len());
    assert!(plain.iter().all(|r| r.moisture > 0.0), "every stock reads water");
    for threads in [1, 4] {
        let (mut w, mut i, mut slots) = (Vec::new(), Vec::new(), Vec::new());
        let reads = crate::step::with_test_pieces(false, 2, || {
            drink_wants(config, field, &mine, &areas, &view, &mut w, &mut i, &mut slots, dt, threads)
        });
        assert_eq!(reads.iter().map(read_bits).collect::<Vec<_>>(), plain.iter().map(read_bits).collect::<Vec<_>>(), "{threads} workers: reads");
        let bits = |v: &[(u32, u32, f64)]| v.iter().map(|&(a, b, c)| (a, b, c.to_bits())).collect::<Vec<_>>();
        assert_eq!(bits(&w), bits(&pw), "{threads} workers: wants");
        assert_eq!(i, pi, "{threads} workers: ids");
        // Each stock's slot hint is its cell's slot.
        assert_eq!(slots.len(), i.len());
        for (&slot, &(site, _)) in slots.iter().zip(&i) {
            assert_eq!(field.cells()[slot as usize].site, site, "{threads} workers: a hint names its stock's cell");
        }
    }
}

// ------------------------------------------------------------------ the ground walk

/// Property: walking ascending sites, galloping from one past the last slot finds the slot a
/// whole-list binary search finds, and makes a missing entry where it does, on lists of every
/// size and gap (the walk's sites a random ascending mix of held and missing ones).
#[test]
fn a_ground_walk_from_the_last_slot_finds_what_a_search_finds() {
    for case in 1..=200u64 {
        let mut g = Gen(case.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
        let n = g.below(300) as u32;
        let mut sites: Vec<Site> = (0..n).map(|_| Site { x: g.below(20) as u32, y: g.below(4) as u32, z: g.below(20) as u32 }).collect();
        sites.sort_unstable();
        sites.dedup();
        let mut fast: Vec<Ground> = sites.iter().map(|&s| Ground::new(s, 1.0)).collect();
        let mut plain = fast.clone();
        let mut walk: Vec<Site> = (0..g.below(60)).map(|_| Site { x: g.below(20) as u32, y: g.below(4) as u32, z: g.below(20) as u32 }).collect();
        walk.sort_unstable();
        walk.dedup();
        let mut from = 0;
        for &s in &walk {
            let want = ground_slot(&mut plain, s);
            let got = ground_slot_from(&mut fast, s, from);
            assert_eq!(got, want, "case {case}: the slot of {s:?}");
            from = got + 1;
        }
        let order = |v: &[Ground]| v.iter().map(|g| (g.site, g.mineral.to_bits())).collect::<Vec<_>>();
        assert_eq!(order(&fast), order(&plain), "case {case}: the same entries made in the same places");
    }
}

// ------------------------------------------------------------------ the credit

/// A credit with right hints, wrong hints (every stock's hint another cell's) and none at all
/// sets every named stock's water to its own share and no other stock's.
#[test]
fn a_credit_through_stale_hints_credits_the_named_stocks() {
    let world = plain_world();
    let flora = founded(field_config(1), &world);
    let base = flora.field.clone();
    let mine = base.members(&Active::all());
    let (mut ids, mut right) = (Vec::new(), Vec::new());
    for &i in &mine {
        let c = &base.cells()[i as usize];
        for s in &c.stocks {
            ids.push((c.site, s.species));
            right.push(i);
        }
    }
    let n = base.len() as u32;
    let wrong: Vec<u32> = right.iter().map(|&i| (i + 1) % n).collect();
    let past: Vec<u32> = right.iter().map(|_| n + 7).collect();
    // Credit every other stock, so an uncredited stock shows a stray write.
    let named: Vec<(Site, Species)> = ids.iter().copied().step_by(2).collect();
    let pick = |v: &[u32]| v.iter().copied().step_by(2).collect::<Vec<u32>>();
    let got: Vec<f64> = (0..named.len()).map(|k| 1.0 + k as f64 / 7.0).collect();
    for (what, hints) in [("right", pick(&right)), ("wrong", pick(&wrong)), ("past the end", pick(&past)), ("none", Vec::new())] {
        let mut field = base.clone();
        credit(&mut field, &named, &hints, &got);
        for c in field.cells() {
            for s in &c.stocks {
                let want = named.iter().position(|&k| k == (c.site, s.species)).map_or(0.0, |k| got[k]);
                assert_eq!(s.water_m3.to_bits(), want.to_bits(), "{what} hints: {:?} {:?}", c.site, s.species);
            }
        }
    }
}

// ------------------------------------------------------------------ the whole step

fn field_bits(flora: &Flora) -> String {
    let field = &flora.field;
    let cells: Vec<String> = field.sorted().map(|c| format!("{c:?}")).collect();
    let seeds: Vec<String> = field.seeds_sorted().map(|d| format!("{d:?}")).collect();
    format!("{cells:?}\n{seeds:?}\n{:?}", flora.ledger)
}

/// A sliced field world with spread and seed steps to the same field, seed density and
/// ledger on one worker and on four (chunks of two items: every parallel piece splits),
/// through the field's drink, prune, root access, showing and split.
#[test]
fn a_sliced_field_steps_the_same_on_one_worker_and_on_four() {
    let run = |threads: usize| {
        let mut world = plain_world();
        let mut flora = founded(field_config(4), &world);
        crate::step::with_test_pieces(false, 2, || {
            for _ in 0..48 {
                world.step();
                flora.step_clocked(&mut world, threads);
            }
        });
        flora
    };
    let (one, four) = (run(1), run(4));
    assert!(one.field.len() > 100 && !one.field.seeds().is_empty(), "the fixture spreads and seeds");
    assert_eq!(field_bits(&one), field_bits(&four));
}
