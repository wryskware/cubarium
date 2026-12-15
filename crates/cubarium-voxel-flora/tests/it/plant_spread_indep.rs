//! **PLANT-SPREAD, independent pass.** The plant step spread over its clock
//! (`FloraConfig::plant_slices`, random tiles `plant_slice_tile`), checked through the public
//! layer only, against laws read off the requirements rather than the implementation:
//!
//! - every stand and every vine steps once per clock, on one fixed tick of it, and its steps
//!   together cover every tick since the layer began (no gap, no double) — for 1, 2, 3, 7,
//!   20, 40 and a clamped 55 slices, x bands and tiles that do and don't divide the world;
//! - a reader of the change list that follows it every tick, every few ticks, or far
//!   behind, holds exactly what a whole read gives (the dependent structures' contract);
//! - a vine face that changes owner steps with its new owner's slice;
//! - over a clock, plant mass and ground litter lie between the whole step's at the two
//!   clock ends bracketing it.
//!
//! The exact-time oracle is a clock that adds the step's `dt` and nothing else: a dry stand's
//! curing clock `dry_s` (`cure_step`: `dry_s += dt` while its root box is below `cure_water`;
//! the fixture sets `cure_after_s` beyond the run so it never cures) and a dry vine's `dry_s`
//! (`v.dry_s += dt` while its root water is below `dry_water`). Hand-built plots; no tuned
//! number is pinned: every rate the fixture leans on is set here explicitly.

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Materials, World};
use cubarium_voxel_flora::{
    Command, CoveredFace, Face, FaceDir, Flora, FloraConfig, Ground, Site, Species, Stand, TouchCursor, VineSeed,
};

const E: u32 = 40;

/// A soil strip `width × depth`, two voxels deep, `pore` of its capacity wet, no rain.
fn plot(width: u32, depth: u32, pore: f64) -> World {
    plot_with(width, depth, |_| pore)
}

/// [`plot`] with row `z` wetted to `pore(z)`.
fn plot_with(width: u32, depth: u32, pore: impl Fn(u32) -> f64) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 1.0, seed: 11, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config.clone());
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                if pore(z) > 0.0 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore(z) * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The clock of `E` ticks over `slices`, tiles of `tile` columns (0: bands of x); a dry
/// bloomcrown's curing clock runs and never reaches a cure inside a test.
fn layer(slices: u32, tile: u32) -> FloraConfig {
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: tile, ..FloraConfig::default() };
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    c
}

/// One world tick and the layer's clocked tick: the chained schedule (`step_clocked`), or
/// the overlapped one's parts (`begin_planned_clocked` … `finish_planned`, then the drink
/// settled), run before the world's own step as the simulation's serial path runs them.
/// Returns the world tick the layer's call read.
fn tick(flora: &mut Flora, world: &mut World, planned: bool) -> u64 {
    if planned {
        let t = world.tick();
        if let Some(mut step) = flora.begin_planned_clocked(world, 1) {
            flora.read_planned(&mut step, world, 1);
            flora.plan_drink(&mut step, world, 1);
            flora.finish_planned(step, world, 1);
        }
        world.step();
        flora.settle_drink(world);
        t
    } else {
        world.step();
        flora.step_clocked(world, 1);
        world.tick()
    }
}

/// The slot slice `k` of `slices` keeps on the clock (brief C: `tick mod E = ⌊k·E/S⌋`).
fn slots(slices: u32) -> Vec<u64> {
    let s = u64::from(slices.clamp(1, E));
    (0..s).map(|k| k * u64::from(E) / s).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12)
}

/// **Every stand steps once per clock, on one fixed tick of it, and its steps cover every
/// tick since the layer began, whatever the slice count and tiling.** 42 bloomcrowns on a
/// dry 40 × 8 strip, three clocks. Per stand, the ticks its curing clock moved on: one
/// residue mod `E`, one of the schedule's slots, three times; each move is the time since
/// its last (the first, since the layer began; later ones, exactly `E·DT`). One slice is the
/// whole clock (residue 0 everywhere); more spread over more than one tick; bands keep the
/// order of x, and a tile's stands share their tick. Tiles of 4 (30 tiles: 3 and 7 slices
/// don't divide them) and 16 (a narrow last tile, fewer tiles than most slice counts).
#[test]
fn every_stand_covers_every_tick_once_per_clock_for_any_slice_count_and_tiling() {
    let (w, d) = (40u32, 8u32);
    let cases: Vec<(u32, u32, bool)> = [0u32, 4, 16]
        .iter()
        .flat_map(|&tile| [1u32, 2, 3, 7, 20, 40, 55].map(move |s| (s, tile, false)))
        .chain([(7, 4, true), (20, 16, true), (1, 0, true)])
        .collect();
    for (slices, tile, planned) in cases {
        let label = format!("slices {slices} tile {tile} planned {planned}");
        let mut world = plot(w, d, 0.0);
        let mut flora = Flora::new(layer(slices, tile));
        for x in (0..i64::from(w)).step_by(3) {
            for z in (0..d).step_by(3) {
                assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }), "{label}: seed");
            }
        }
        let n = flora.view().stands.len();
        assert_eq!(n, 14 * 3);
        // Per stand id: its site and the (call, world tick, dry_s) of every move.
        let mut moves: BTreeMap<u64, (Site, Vec<(u64, u64, f64)>)> = BTreeMap::new();
        let mut last: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
        assert!(last.values().all(|&v| v == 0.0), "{label}: founders start their clock at 0");
        for call in 1..=u64::from(3 * E) {
            let t = tick(&mut flora, &mut world, planned);
            for s in flora.view().stands.iter() {
                let was = last.insert(s.id, s.dry_s).unwrap_or_else(|| panic!("{label}: stand {} born on a dry plot", s.id));
                if s.dry_s != was {
                    moves.entry(s.id).or_insert((s.site, Vec::new())).1.push((call, t, s.dry_s));
                }
            }
        }
        assert_eq!(flora.view().stands.len(), n, "{label}: no stand died or was born");
        assert_eq!(moves.len(), n, "{label}: every stand stepped");
        let allowed = slots(slices);
        let mut residue_of: BTreeMap<u64, u64> = BTreeMap::new();
        for (id, (site, m)) in &moves {
            let r = m[0].1 % u64::from(E);
            assert!(m.iter().all(|x| x.1 % u64::from(E) == r), "{label}: stand {id} at {site:?} moved on ticks {m:?}");
            assert_eq!(m.len(), 3, "{label}: stand {id} at {site:?} stepped {} times in three clocks: {m:?}", m.len());
            assert!(allowed.contains(&r), "{label}: stand {id} stepped on slot {r}, not one of the schedule's {allowed:?}");
            let mut prev_call = 0;
            let mut prev = 0.0;
            for &(call, _, dry) in m {
                let want = (call - prev_call) as f64 * DT;
                assert!(close(dry - prev, want), "{label}: stand {id}'s step at call {call} covered {} s, not {want} s", dry - prev);
                if prev_call > 0 {
                    assert_eq!(call - prev_call, u64::from(E), "{label}: stand {id}: a clock between steps");
                }
                prev_call = call;
                prev = dry;
            }
            residue_of.insert(*id, r);
        }
        let sites: BTreeMap<u64, Site> = moves.iter().map(|(id, (s, _))| (*id, *s)).collect();
        let distinct: std::collections::BTreeSet<u64> = residue_of.values().copied().collect();
        if slices.clamp(1, E) == 1 {
            assert_eq!(distinct.into_iter().collect::<Vec<_>>(), vec![0], "{label}: one slice is the whole step on the clock's own tick");
        } else {
            assert!(distinct.len() >= 2, "{label}: the work spreads over more than one tick: {distinct:?}");
        }
        if tile == 0 {
            // Bands of x: a slice further along x steps later in the clock.
            let mut by_x: Vec<(u32, u64)> = residue_of.iter().map(|(id, r)| (sites[id].x, *r)).collect();
            by_x.sort();
            assert!(by_x.windows(2).all(|p| p[0].1 <= p[1].1), "{label}: bands keep x's order: {by_x:?}");
        } else {
            let mut by_tile: BTreeMap<(u32, u32), u64> = BTreeMap::new();
            for (id, r) in &residue_of {
                let key = (sites[id].x / tile, sites[id].z / tile);
                let first = *by_tile.entry(key).or_insert(*r);
                assert_eq!(first, *r, "{label}: tile {key:?}'s stands step together");
            }
        }
    }
}

// ----------------------------------------------------------------- the change list's reader

/// What a reader of the layer holds: every stand, ground entry and covered face slot.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    stands: Vec<Stand>,
    ground: Vec<Ground>,
    faces: Vec<Option<CoveredFace>>,
}

/// The fields the change list says it does not list: a stand's drink receipt and a ground
/// entry's fragmentation clock (`touched.rs`'s module note).
fn unlisted(mut h: Held) -> Held {
    for s in &mut h.stands {
        s.water_m3 = 0.0;
    }
    for g in &mut h.ground {
        g.fragmented_s = 0.0;
    }
    h
}

fn whole(f: &Flora) -> Held {
    let v = f.view();
    Held {
        stands: v.stands.to_vec(),
        ground: v.ground.to_vec(),
        faces: (0..v.cover.face_count()).map(|i| v.cover.in_slot(i).copied()).collect(),
    }
}

/// A consumer following the list (`design/handoffs/plant-spread-encoder-2026-11-02.md`):
/// on `None` it reads whole; on `Some` it moves its stands by the splices (every kept entry
/// to where `map` sends it, every other position read afresh), re-reads the stands, ground
/// sites and face slots listed, and reads the whole ground if a step says it may have moved
/// anywhere.
struct Reader {
    held: Held,
    cursor: TouchCursor,
    every: u64,
    caught_up: u64,
    restarted: u64,
}

impl Reader {
    fn new(f: &Flora, every: u64) -> Reader {
        Reader { held: whole(f), cursor: f.view().touch_cursor(), every, caught_up: 0, restarted: 0 }
    }

    fn follow(&mut self, f: &Flora, label: &str) {
        let v = f.view();
        match v.touched_since(self.cursor) {
            None => {
                self.restarted += 1;
                self.held = whole(f);
            }
            Some(t) => {
                self.caught_up += 1;
                if let Some(sp) = &t.splices {
                    assert_eq!(sp.from_len as usize, self.held.stands.len(), "{label}: the splices start from the reader's list");
                    assert_eq!(sp.to_len as usize, v.stands.len(), "{label}: the splices end at the list now");
                    let mut next: Vec<Option<Stand>> = vec![None; v.stands.len()];
                    for (i, s) in self.held.stands.iter().enumerate() {
                        if let Some(j) = sp.map(i as u32) {
                            assert!(next[j as usize].is_none(), "{label}: two kept stands map to {j}");
                            next[j as usize] = Some(*s);
                        }
                    }
                    for (j, slot) in next.iter_mut().enumerate() {
                        if slot.is_none() {
                            assert!(sp.list().iter().any(|s| s.new_range().contains(&j)), "{label}: position {j} is neither kept nor in a new run");
                            *slot = Some(v.stands[j]);
                        }
                    }
                    self.held.stands = next.into_iter().map(|s| s.expect("filled")).collect();
                }
                for &i in t.stands.iter() {
                    self.held.stands[i as usize] = v.stands[i as usize];
                }
                if t.ground_all {
                    self.held.ground = v.ground.to_vec();
                } else {
                    for &site in t.ground {
                        let at = self.held.ground.binary_search_by_key(&site, |g| g.site);
                        match (v.ground_at(site), at) {
                            (Some(g), Ok(i)) => self.held.ground[i] = g.clone(),
                            (Some(g), Err(i)) => self.held.ground.insert(i, g.clone()),
                            (None, Ok(i)) => {
                                self.held.ground.remove(i);
                            }
                            (None, Err(_)) => {}
                        }
                    }
                }
                self.held.faces.resize(v.cover.face_count(), None);
                for &s in t.faces {
                    if (s as usize) < self.held.faces.len() {
                        self.held.faces[s as usize] = v.cover.in_slot(s as usize).copied();
                    }
                }
            }
        }
        self.cursor = v.touch_cursor();
        let (got, want) = (unlisted(self.held.clone()), unlisted(whole(f)));
        if got != want {
            let first = |a: &[Stand], b: &[Stand]| a.iter().zip(b).position(|(x, y)| x != y);
            let gfirst = got.ground.iter().zip(&want.ground).position(|(x, y)| x != y);
            panic!(
                "{label}: the reader (every {}) holds what a whole read does not: stands {}/{} first differing {:?} ({:?}); ground {}/{} first differing {:?} ({:?}); faces {}/{} equal {}",
                self.every,
                got.stands.len(),
                want.stands.len(),
                first(&got.stands, &want.stands),
                first(&got.stands, &want.stands).map(|i| (got.stands[i], want.stands[i])),
                got.ground.len(),
                want.ground.len(),
                gfirst,
                gfirst.map(|i| (got.ground[i].clone(), want.ground[i].clone())),
                got.faces.len(),
                want.faces.len(),
                got.faces == want.faces,
            );
        }
    }
}

/// A wet 40 × 12 strip of springturf donors that fund a package each step and drop it
/// beside them (births on every slice's tick, many over a tile's edge), bloomcrowns among
/// them, a dry band where weak stands starve (deaths), and two latticevines on a wall (their
/// faces in the list); decomposition left on, so litter both arrives and goes.
fn busy(slices: u32, tile: u32) -> (World, Flora) {
    let (w, d) = (40u32, 12u32);
    // A dry band at z = 10..12.
    let mut world = plot_with(w, d, |z| if z >= 10 { 0.0 } else { 0.6 });
    // A rock wall along x at z = 6, x 14..=22, three voxels over the soil.
    for x in 14..=22 {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 6, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: tile, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    // The dry band's umbrellafronds cannot pay their upkeep: they starve inside a clock.
    c.species_mut(Species::Umbrellafrond).maintenance *= 1e4;
    let mut flora = Flora::new(c);
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        for z in [1u32, 4, 8] {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: turf_wood }));
        }
    }
    for x in (3..i64::from(w)).step_by(8) {
        assert!(flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    }
    // The dry band: stands at their smallest, which their upkeep diebacks below living.
    let alive = flora.config().species(Species::Umbrellafrond).alive_min;
    for x in (0..i64::from(w)).step_by(2) {
        for z in 10..d {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood: alive * 1.0001 }));
        }
    }
    for (root_x, faces) in [(16u32, [16u32, 17]), (20, [20, 19])] {
        let first = Face::new(root_x, 3, 6, FaceDir::PosZ);
        let seed = VineSeed { root: Site { x: root_x, y: 2, z: 7 }, first, reserve: 0.5, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("a founder vine roots at the wall's foot");
        assert!(flora.cover_face(&world, id, Face::new(faces[1], 3, 6, FaceDir::PosZ), 1.0));
        assert!(flora.cover_face(&world, id, Face::new(faces[0], 4, 6, FaceDir::PosZ), 1.0));
    }
    (world, flora)
}

/// **A reader of the change list holds exactly a whole read after every spread step**:
/// the dependent structures' contract ("never out of sync"). Three readers — every tick,
/// every third tick (several epochs composed), every 30th (past the kept epochs) — follow
/// a busy layer over three clocks, through births, deaths, litter and vine faces, under
/// tiles of 4 and bands; each, whenever it reads, must hold what a whole read holds. The
/// tick-by-tick reader must be able to follow the list (not told to read whole) on the
/// spread ticks, or the list carries nothing.
#[test]
fn a_reader_following_the_change_list_holds_a_whole_read_through_spread_steps() {
    for (slices, tile) in [(7u32, 4u32), (20, 0), (40, 4)] {
        let label = format!("slices {slices} tile {tile}");
        let (mut world, mut flora) = busy(slices, tile);
        let mut readers = [Reader::new(&flora, 1), Reader::new(&flora, 3), Reader::new(&flora, 30)];
        let before = flora.view().ledger.clone();
        let mut faces_listed = 0usize;
        for k in 1..=u64::from(3 * E) {
            let cursor = flora.view().touch_cursor();
            tick(&mut flora, &mut world, false);
            faces_listed += flora.view().touched_since(cursor).map_or(0, |t| t.faces.len());
            for r in &mut readers {
                if k % r.every == 0 {
                    r.follow(&flora, &format!("{label} tick {k}"));
                }
            }
        }
        let after = &flora.view().ledger;
        assert!(after.establishments > before.establishments, "{label}: fixture: births while the readers follow");
        assert!(after.deaths > before.deaths, "{label}: fixture: deaths while the readers follow");
        assert!(faces_listed > 0, "{label}: fixture: the vines' faces moved in the list");
        let r1 = &readers[0];
        assert!(
            r1.caught_up * 10 >= (r1.caught_up + r1.restarted) * 9,
            "{label}: the tick-by-tick reader followed the list on {} ticks and read whole on {}",
            r1.caught_up,
            r1.restarted
        );
        eprintln!(
            "{label}: readers followed/whole: {:?}; births {}, deaths {}",
            readers.iter().map(|r| (r.every, r.caught_up, r.restarted)).collect::<Vec<_>>(),
            after.establishments - before.establishments,
            after.deaths - before.deaths
        );
    }
}

// ------------------------------------------------------------------------------ the vines

/// A rock wall along x at `z = 4` over the whole strip, three voxels over the soil, and
/// `n` latticevines rooted at its south foot at `x = 5 k + 1`, each covering its root's face
/// and the face east of it at `y = 3` and the root face's top neighbour.
fn vine_wall(slices: u32, tile: u32, pore: f64, n: u32) -> (World, Flora) {
    let (w, d) = (40u32, 8u32);
    let mut world = plot(w, d, pore);
    for x in 0..i64::from(w) {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 4, material: Material::Rock });
        }
    }
    let mut c = layer(slices, tile);
    // A dry vine's dormancy is far past the run, so its dry clock only counts.
    c.latticevine.dry_spell_s = 1e9;
    let mut flora = Flora::new(c);
    for k in 0..n {
        let x = 5 * k + 1;
        let first = Face::new(x, 3, 4, FaceDir::NegZ);
        let seed = VineSeed { root: Site { x, y: 2, z: 3 }, first, reserve: 0.5, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("a founder vine roots at the wall's foot");
        assert!(flora.cover_face(&world, id, Face::new(x + 1, 3, 4, FaceDir::NegZ), 1.0));
        assert!(flora.cover_face(&world, id, Face::new(x, 4, 4, FaceDir::NegZ), 1.0));
    }
    (world, flora)
}

/// Every vine's dry clock, and the bits of each of its faces' records, by root.
fn vine_records(flora: &Flora) -> BTreeMap<Site, (f64, Vec<(Face, [u64; 4])>)> {
    let cover = &flora.view().cover;
    cover
        .vines()
        .iter()
        .map(|v| {
            let faces = cover
                .faces_of(v.id)
                .iter()
                .map(|f| (f.face, [f.leafiness.to_bits(), f.spur_timer_s.to_bits(), f.nectar.to_bits(), f.fruit.to_bits()]))
                .collect();
            (v.root, (v.dry_s, faces))
        })
        .collect()
}

/// **Every vine steps once per clock on one tick, its steps covering every tick since the
/// layer began, and its faces move only on that tick** (vines by root). Eight vines on a dry
/// wall, three clocks, tiles of 4 and of 16 and bands, 7 and 20 slices: per vine its dry
/// clock moves three times on one residue, each move the time since its last; every face it
/// owns moves only on its vine's ticks.
#[test]
fn every_vine_and_its_faces_step_once_per_clock_covering_every_tick() {
    for (slices, tile) in [(7u32, 4u32), (20, 16), (20, 0), (1, 4)] {
        let label = format!("slices {slices} tile {tile}");
        let (mut world, mut flora) = vine_wall(slices, tile, 0.0, 8);
        assert_eq!(flora.view().cover.vines().len(), 8, "{label}: fixture");
        let mut last = vine_records(&flora);
        let mut moved: BTreeMap<Site, Vec<(u64, u64, f64)>> = BTreeMap::new();
        let mut face_moves: BTreeMap<Site, Vec<u64>> = BTreeMap::new();
        for call in 1..=u64::from(3 * E) {
            let t = tick(&mut flora, &mut world, false);
            let now = vine_records(&flora);
            assert_eq!(now.len(), last.len(), "{label}: no vine was born or died");
            for (root, (dry, faces)) in &now {
                let (was_dry, was_faces) = &last[root];
                if dry != was_dry {
                    moved.entry(*root).or_default().push((call, t, *dry));
                }
                if faces != was_faces {
                    face_moves.entry(*root).or_default().push(t);
                }
            }
            last = now;
        }
        assert_eq!(moved.len(), 8, "{label}: every vine stepped");
        let mut residues = std::collections::BTreeSet::new();
        for (root, m) in &moved {
            let r = m[0].1 % u64::from(E);
            residues.insert(r);
            assert!(m.iter().all(|x| x.1 % u64::from(E) == r), "{label}: the vine at {root:?} moved on {m:?}");
            assert_eq!(m.len(), 3, "{label}: the vine at {root:?} stepped {} times in three clocks", m.len());
            let (mut pc, mut pd) = (0u64, 0.0);
            for &(call, _, dry) in m {
                let want = (call - pc) as f64 * DT;
                assert!(close(dry - pd, want), "{label}: the vine at {root:?} covered {} s at call {call}, not {want} s", dry - pd);
                (pc, pd) = (call, dry);
            }
            for &t in face_moves.get(root).into_iter().flatten() {
                assert_eq!(t % u64::from(E), r, "{label}: a face of the vine at {root:?} moved on tick {t}, its vine steps on slot {r}");
            }
        }
        if slices > 1 {
            assert!(residues.len() >= 2, "{label}: the vines spread over the clock: {residues:?}");
        }
    }
}

/// **A face that changes owner across slices steps with its new owner's slice.** Two
/// vines on one wall, bands of 4 slices over 40 columns: vine A rooted at x = 8 (band 0)
/// with a weak face at x = 9 (below the contest threshold), vine B rooted at x = 11 (band
/// 1) on the face beside it with far more reserve per face; contests checked every step.
/// B takes A's weak face; before, the face moves only on A's tick; after, only on B's, and
/// once in every later clock. Wet, so every stepped face's records move.
#[test]
fn a_face_taken_by_a_vine_of_another_slice_steps_with_its_new_owner() {
    let (w, d) = (40u32, 8u32);
    let mut world = plot(w, d, 0.6);
    for x in 0..i64::from(w) {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 4, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: 4, plant_slice_tile: 0, ..FloraConfig::default() };
    c.latticevine.contest_check_s = DT;
    let thr = c.latticevine.contest_threshold;
    let mut flora = Flora::new(c);
    let face = |x: u32| Face::new(x, 3, 4, FaceDir::NegZ);
    let a = flora
        .seed_vine(&world, VineSeed { root: Site { x: 8, y: 2, z: 3 }, first: face(8), reserve: 0.01, lineage: None })
        .expect("vine A");
    let b = flora
        .seed_vine(&world, VineSeed { root: Site { x: 11, y: 2, z: 3 }, first: face(11), reserve: 5.0, lineage: None })
        .expect("vine B");
    assert!(flora.cover_face(&world, a, face(9), 0.25 * thr));
    assert!(flora.cover_face(&world, b, face(10), 1.0));
    // Bands of 4 over 40 columns: x 0..10 steps on slot 0, x 10..20 on slot 10.
    let (slot_a, slot_b) = (0u64, 10u64);
    let owner = |f: &Flora| f.view().cover.vines().iter().find(|v| f.view().cover.faces_of(v.id).iter().any(|c| c.face == face(9))).map(|v| v.id);
    let record = |f: &Flora| {
        f.view().cover.vines().iter().flat_map(|v| f.view().cover.faces_of(v.id)).find(|c| c.face == face(9)).map(|c| [c.leafiness.to_bits(), c.spur_timer_s.to_bits(), c.nectar.to_bits(), c.fruit.to_bits()])
    };
    assert_eq!(owner(&flora), Some(a));
    let mut taken_on = None;
    let mut after_b = Vec::new();
    let mut last = record(&flora);
    for _ in 0..4 * E {
        let t = tick(&mut flora, &mut world, false);
        let now = record(&flora);
        let who = owner(&flora);
        if taken_on.is_none() && who == Some(b) {
            taken_on = Some(t);
            assert_eq!(t % u64::from(E), slot_a, "the contest over A's face is A's step's");
        } else if taken_on.is_none() {
            if now != last {
                assert_eq!(t % u64::from(E), slot_a, "A's face moved on tick {t} before it changed hands");
            }
        } else if now != last {
            assert_eq!(who, Some(b), "the face stays B's");
            assert_eq!(t % u64::from(E), slot_b, "the face, now B's, moved on tick {t}: not B's slot");
            after_b.push(t);
        }
        last = now;
    }
    let taken = taken_on.expect("fixture: B takes A's weak face inside four clocks");
    let clocks_after = (u64::from(4 * E) - taken) / u64::from(E);
    assert!(clocks_after >= 1, "fixture: a clock left after the take");
    assert!(after_b.len() as u64 >= clocks_after, "the taken face stepped {} times in {clocks_after} clocks after the take: {after_b:?}", after_b.len());
    for p in after_b.windows(2) {
        assert_eq!(p[1] - p[0], u64::from(E), "once a clock: {after_b:?}");
    }
}

// ------------------------------------------------------------------------- the totals

/// Plant mass (every stand's wood, foliage, reserve and parcel, and every vine's reserve)
/// and ground litter.
fn totals(f: &Flora) -> (f64, f64) {
    let v = f.view();
    let plant: f64 = v.stands.iter().map(|s| s.wood + s.foliage + s.reserve + s.parcel).sum::<f64>() + v.cover.vines().iter().map(|x| x.reserve).sum::<f64>();
    let litter: f64 = v.ground.iter().map(|g| g.litter).sum();
    (plant, litter)
}

fn assert_closed(f: &Flora, when: &str) {
    let v = f.view();
    let o = v.organic() - v.ledger.expected_organic();
    let n = v.mineral() - v.ledger.expected_mineral();
    assert!(o.abs() <= 1e-9 * v.organic().abs().max(1.0), "{when}: organic residual {o}");
    assert!(n.abs() <= 1e-9 * v.mineral().abs().max(1.0), "{when}: mineral residual {n}");
}

/// **Over a clock, the spread layer's plant mass and litter lie between the whole step's at
/// the two clock ends bracketing it.** At the end of clock `n`, slice `k` has covered the
/// ticks up to `(n − 1)·E + slot_k`, somewhere in the clock: with isolated stands growing
/// and litter only arriving (decomposition 0), each total is then between the whole layer's
/// after its `(n − 1)`th and `n`th steps. Slack: a tenth of one clock's change, for the
/// different step lengths (the first step's partial span) and edge order effects; a double
/// step overshoots by a whole clock's change, a skipped or one-tick step falls a clock short.
/// Both layers' ledgers close.
#[test]
fn a_spread_clocks_plant_mass_and_litter_lie_between_the_whole_steps_bracketing_it() {
    for (slices, tile) in [(7u32, 4u32), (40, 0)] {
        let label = format!("slices {slices} tile {tile}");
        let make = |s: u32| {
            let world = plot(40, 8, 0.6);
            let mut c = FloraConfig { step_every: E, plant_slices: s, plant_slice_tile: tile, decomposition: 0.0, ..FloraConfig::default() };
            c.species_mut(Species::Bloomcrown).propagule_rate = 0.0;
            let mut f = Flora::new(c);
            let half_bc = 0.5 * f.config().species(Species::Bloomcrown).wood_max;
            for x in (1..40).step_by(4) {
                for z in [1u32, 5] {
                    assert!(f.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: half_bc }));
                }
            }
            (world, f)
        };
        let (mut wa, mut whole) = make(1);
        let (mut wb, mut spread) = make(slices);
        let mut ends = vec![totals(&whole)];
        for n in 1..=4u32 {
            for _ in 0..E {
                tick(&mut whole, &mut wa, false);
                tick(&mut spread, &mut wb, false);
            }
            let (lo, hi) = (*ends.last().expect("a start"), totals(&whole));
            ends.push(hi);
            assert!(hi.0 > lo.0 && hi.1 > lo.1, "{label}: fixture: the whole layer grows and sheds every clock: {lo:?} to {hi:?}");
            if n == 1 {
                continue;
            }
            let got = totals(&spread);
            for (what, g, l, h) in [("plant mass", got.0, lo.0, hi.0), ("litter", got.1, lo.1, hi.1)] {
                let slack = 0.1 * (h - l);
                assert!(g >= l - slack && g <= h + slack, "{label} clock {n}: spread {what} {g} outside the whole step's [{l}, {h}] ± {slack}");
            }
        }
        assert_closed(&whole, &format!("{label} whole"));
        assert_closed(&spread, &format!("{label} spread"));
    }
}

// ------------------------------------------------------- a slice on the clock's own tick

/// **A slice whose tick is the whole step's steps its stands exactly as the whole step
/// does.** Bands of 4 over 40 columns: band 0 (x 0..10) steps on slot 0, the whole step's
/// tick, with the whole step's `dt` from the start. With every stand, and everything they
/// drop, inside band 0 and away from its edges (x 3..=6, so no reach crosses into another
/// band), nothing of another slice can reach them, and the spread layer must hold the very
/// same stands and ground, bit for bit, as the whole layer after each clock: every phase a
/// slice runs is the whole step's, read over the slice. Wet soil, growing bloomcrowns and
/// springturf, litter falling and decomposing.
#[test]
fn a_slice_on_the_clocks_own_tick_steps_its_stands_exactly_as_the_whole_step() {
    let make = |slices: u32| {
        let world = plot(40, 8, 0.6);
        let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
        for s in [Species::Bloomcrown, Species::Springturf] {
            c.species_mut(s).propagule_rate = 0.0;
        }
        let mut f = Flora::new(c);
        let bc_max = f.config().species(Species::Bloomcrown).wood_max;
        let st_max = f.config().species(Species::Springturf).wood_max;
        for (x, z, species, wood) in [(3, 1, Species::Bloomcrown, 0.5 * bc_max), (6, 5, Species::Bloomcrown, 0.8 * bc_max), (4, 3, Species::Springturf, 0.33 * st_max), (5, 6, Species::Springturf, 0.5 * st_max)] {
            assert!(f.apply(&world, Command::Seed { x, z, species, wood }), "seed at {x}, {z}");
        }
        (world, f)
    };
    let (mut wa, mut whole) = make(1);
    let (mut wb, mut spread) = make(4);
    let start = whole.view().stands.to_vec();
    for n in 1..=4 {
        for _ in 0..E {
            tick(&mut whole, &mut wa, false);
            tick(&mut spread, &mut wb, false);
        }
        let (a, b) = (whole.view(), spread.view());
        assert!(a.stands.iter().zip(&start).any(|(x, y)| x.wood != y.wood), "fixture: the stands grow");
        assert_eq!(a.stands.len(), b.stands.len(), "clock {n}: the same stands");
        for (x, y) in a.stands.iter().zip(b.stands.iter()) {
            assert_eq!(x, y, "clock {n}: the stand at {:?}", x.site);
        }
        assert_eq!(a.ground.len(), b.ground.len(), "clock {n}: the same ground entries");
        for (x, y) in a.ground.iter().zip(b.ground.iter()) {
            assert_eq!(x, y, "clock {n}: the ground at {:?}", x.site);
        }
    }
}
