//! **SIM3X-EDITS, the independent pass on the beacons**: after colony edits (a dig, a build, a
//! fell) the beacons patched from the terrain's edit record and the plant layer's journal must
//! be, entry for entry and to the bit (sky included), what a build from nothing gives, and
//! their spatial index must answer as a build's. Aimed at what the implementer's tests do not
//! reach: a torus (both seams), the single-slice plant clock (the median tree) beside a sliced
//! one (the cells), plant steps between edits (the ordered spread index in place when the sky
//! is patched), terrain and plant edits in one interval, an emitter shaded while dormant, a
//! reader behind the journal or across a load.
//!
//! Every expectation is a build from nothing; a fixture check makes sure each edit changed what
//! a fresh build gives, so that an edit the patch ignored would fail.

use super::*;
use cubarium_voxel::{CellEdit, Topology};
use cubarium_voxel_flora::DugParcel;

/// Wide enough that a sky fan's reach from a low edit is far shorter than the way round
/// without the seam: an edit across a seam is then found only through the wrap.
const TW: u32 = 32;
const TH: u32 = 14;
const TD: u32 = 32;
const TSY: u32 = 3;
const TWALL: u32 = 10;
const STEP_EVERY: u32 = 6;

/// A torus plain with a rock wall under a latticevine in flower, flowering stands and
/// glowcaps, three of them in corner columns of the seams; grown a while.
/// `(world, flora, the vine's root)`.
fn torus_scene(seed: u64, slices: u32) -> (World, Flora, Site) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: TW,
        height: TH,
        depth: TD,
        voxel_m: V,
        seed,
        topology: Topology::Torus,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc_m3 = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..TD {
        for x in 0..i64::from(TW) {
            for y in 1..=TSY {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc_m3 });
            }
        }
        for y in TSY + 1..=TSY + 4 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(TWALL), y, z, material: Material::Rock });
        }
    }
    let mut fc = FloraConfig { step_every: STEP_EVERY, plant_slices: slices, plant_slice_tile: 4, ..FloraConfig::default() };
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        fc.species_mut(sp).nectar_per_s = 1e-3;
        fc.species_mut(sp).nectar_cap = 2e-3;
    }
    let mut flora = Flora::new(fc);
    // The corners first (a glowcap on the far corner, a flower on the near one), then others.
    // The columns (0..2, 0..2) are kept bare for a pillar over the corner (no plant there).
    let mut sites = vec![(TW - 1, TD - 1, Species::Glowcap), (2, 3, Species::Bloomcrown), (TW - 1, 0, Species::Lanternberry), (0, TD - 1, Species::Glowcap)];
    let mut taken: std::collections::BTreeSet<(u32, u32)> = sites.iter().map(|s| (s.0, s.1)).chain([(0, 0), (1, 0), (0, 1), (1, 1)]).collect();
    for k in 0..18 {
        let (x, z) = loop {
            let x = rng.below(u64::from(TW)) as u32;
            let z = rng.below(u64::from(TD)) as u32;
            if x + 1 != TWALL && x != TWALL && taken.insert((x, z)) {
                break (x, z);
            }
        };
        sites.push((x, z, [Species::Bloomcrown, Species::Lanternberry, Species::Glowcap][k % 3]));
    }
    for (x, z, species) in sites {
        let wood = flora.config().species(species).wood_max * (0.5 + 0.4 * rng.unit());
        if species == Species::Glowcap {
            let mass = flora.config().mycelium.troop_min_kg;
            flora.seed_troop(&world, Site { x, y: TSY, z }, mass, mass).unwrap();
        } else {
            assert!(flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }), "fixture: a {species:?} on ({x}, {z})");
        }
    }
    let root = Site { x: TWALL - 1, y: TSY, z: 0 };
    let first = Face::new(TWALL, TSY + 1, 0, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed { root, first, reserve: 100.0, lineage: None }).expect("fixture: the vine");
    let mut faces = vec![first];
    for z in 0..TD {
        for y in TSY + 1..=TSY + 4 {
            let f = Face::new(TWALL, y, z, FaceDir::NegX);
            if f != first && rng.below(4) != 0 && flora.cover_face(&world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    let flower = |flora: &mut Flora, rng: &mut Rng| {
        for &f in &faces {
            if flora.view().cover.face(f).is_some() && rng.below(2) == 0 {
                flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit()));
            }
        }
    };
    flower(&mut flora, &mut rng);
    for _ in 0..3 * STEP_EVERY {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    if flora.view().cover.flowers().next().is_none() {
        flower(&mut flora, &mut rng);
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    (world, flora, root)
}

/// One colony commit of `cells` (each `(x, y, z, new material)`), in the order
/// `cubarium_voxel_colony::commit` makes it: each dug cell's face excavated, each fill's
/// covered face excavated, the batch written, the faces it exposed marked, a covered face's
/// life handed back on the new top. What was dug out is carried off.
fn commit(world: &mut World, flora: &mut Flora, cells: &[(u32, u32, u32, Material)]) {
    let height = world.config().height;
    let solid = |w: &World, x: u32, y: u32, z: u32| w.view().material_at(i64::from(x), y, z).is_solid();
    let site = |x, y, z| Site { x, y, z };
    let mut covered: Vec<(Site, DugParcel)> = Vec::new();
    for &(x, y, z, to) in cells {
        if solid(world, x, y, z) {
            let _ = flora.excavate(site(x, y, z));
        }
        if to.is_solid() && y > 0 && solid(world, x, y - 1, z) {
            covered.push((site(x, y, z), flora.excavate(site(x, y - 1, z))));
        }
    }
    let edits: Vec<CellEdit> = cells.iter().map(|&(x, y, z, material)| CellEdit { x: i64::from(x), y, z, material }).collect();
    world.apply_batch(&edits);
    let mut exposed = Vec::new();
    for &(x, y, z, _) in cells {
        if solid(world, x, y, z) && (y + 1 >= height || !solid(world, x, y + 1, z)) {
            exposed.push(site(x, y, z));
        }
        if !solid(world, x, y, z) && y > 0 && solid(world, x, y - 1, z) {
            exposed.push(site(x, y - 1, z));
        }
    }
    exposed.sort();
    exposed.dedup();
    flora.expose(&exposed);
    for (s, p) in covered {
        if p != DugParcel::default() {
            let _ = flora.return_from_colony(s, p);
        }
    }
}

fn nf() -> f64 {
    crate::FaunaConfig::default().scent.nectar_full
}

/// Read `cached` and a build from nothing on the same view; the patched one must be the
/// build, list, shares, cells (on a sliced clock) and neighbourhood queries (either index).
/// Returns the fresh one.
fn read(cached: &mut Beacons, world: &World, fv: &FloraView<'_>, what: &str) -> Beacons {
    let view = world.view();
    cached.refresh_clocked(&view, fv, nf(), true);
    let mut fresh = Beacons::default();
    fresh.refresh_clocked(&view, fv, nf(), true);
    let list = |b: &Beacons| b.list.iter().map(bits).collect::<Vec<_>>();
    let shares = |b: &Beacons| b.scent.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(list(cached), list(&fresh), "{what}: the list");
    assert_eq!(shares(cached), shares(&fresh), "{what}: the shares");
    if let (Some(g), Some((w, d, v))) = (&cached.grid, cached.grid_dims) {
        assert!(g.same_as_live(&cached.built, &cached.built_scent, Some(&cached.live), w, d, v), "{what}: the cells are their build's");
    }
    let ring = view.config.wrap_m();
    for b in fresh.list.iter() {
        for p in [(b.x, b.y_m, b.z), ((b.x + 1.5 * V).rem_euclid(f64::from(TW) * V), b.y_m + V, (b.z + 1.5 * V).rem_euclid(f64::from(TD) * V))] {
            let near = |c: &Beacons| -> Vec<_> {
                let mut v: Vec<_> = c
                    .nearby(p, ring, 1.0)
                    .into_iter()
                    .map(|i| c.list[i])
                    .filter(|x| {
                        let (dx, dz) = ring.delta((p.0, p.2), (x.x, x.z));
                        let dy = x.y_m - p.1;
                        (dx * dx + dy * dy + dz * dz).sqrt() <= 1.0
                    })
                    .map(|x| bits(&x))
                    .collect();
                v.sort_by(|a, b| a.1.cmp(&b.1).then(a.3.cmp(&b.3)));
                v
            };
            assert_eq!(near(cached), near(&fresh), "{what}: the beacons within 1 m of {p:?}");
        }
    }
    fresh
}

fn listed(b: &Beacons) -> Vec<(BeaconKind, [u64; 5], bool, u64)> {
    b.list.iter().map(bits).collect()
}

/// The beacon standing over `s`'s column, if any (a stand's beacon is at its column's centre).
fn beacon_over(b: &Beacons, s: Site) -> Option<Beacon> {
    let (x, z) = ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V);
    b.list.iter().copied().find(|e| e.x.to_bits() == x.to_bits() && e.z.to_bits() == z.to_bits())
}

fn tick(world: &mut World, flora: &mut Flora) {
    world.step();
    flora.step_clocked(world, 1);
}

/// **Edits across both seams, on the top row, in one interval with plant edits, a vine's root,
/// a dormant emitter shaded: the patched beacons are a build at every read**, read in the same
/// plant tick as the edit and again after plant steps, on one slice (the median tree) and five
/// (the cells).
#[test]
fn colony_edits_across_both_seams_leave_the_beacons_a_full_build() {
    for (seed, slices) in [(7u64, 1u32), (23, 5)] {
        let (mut world, mut flora, root) = torus_scene(seed, slices);
        let mut cached = Beacons::default();
        let mut before = read(&mut cached, &world, &flora.view(), "start");
        for step in 0..6 {
            let what = format!("seed {seed} slices {slices} step {step}");
            let (full, sky_reads) = (cached.full, cached.sky_reads);
            match step {
                // A roof on the top row over the columns one to five past the far corner on
                // both axes, and a pillar on the two columns diagonally past it, from just over
                // the ground: every edited cell is across both seams from the corner glowcap.
                0 => {
                    let corner = Site { x: TW - 1, y: TSY, z: TD - 1 };
                    let was = beacon_over(&before, corner).expect("fixture: the corner glowcap is a beacon");
                    let mut roof = Vec::new();
                    for dx in 1..=5 {
                        for dz in 1..=5 {
                            roof.push(((TW - 1 + dx) % TW, TH - 1, (TD - 1 + dz) % TD, Material::Rock));
                        }
                    }
                    for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        // From one cell over the ground (nothing under it to excavate).
                        for y in TSY + 2..TSY + 8 {
                            roof.push((x, y, z, Material::Rock));
                        }
                    }
                    commit(&mut world, &mut flora, &roof);
                    let fresh = read(&mut cached, &world, &flora.view(), &what);
                    let now = beacon_over(&fresh, corner).expect("the corner glowcap stays a beacon");
                    assert!(now.sky < was.sky, "fixture {what}: the roof across the seams shades the corner glowcap ({} -> {})", was.sky, now.sky);
                    // The claim: a few cells of terrain are patched, not rebuilt.
                    assert_eq!(cached.full, full, "{what}: a 49-cell edit is patched, not built whole");
                    assert!(cached.sky_reads > sky_reads, "{what}: the shaded glowcap's sky was read again");
                }
                // A flower felled, read in the same plant tick as the read before it.
                1 => {
                    let st = *flora.view().stands.iter().find(|s| s.nectar > 0.0 && beacon_over(&before, s.site).is_some()).expect("fixture: a stand in flower");
                    flora.fell_stand(st.id).unwrap();
                    let fresh = read(&mut cached, &world, &flora.view(), &what);
                    assert!(beacon_over(&fresh, st.site).is_none() && beacon_over(&cached, st.site).is_none(), "{what}: the felled flower is gone at once");
                }
                // In one interval: a flower's support dug out from under it, and a rock built
                // two cells over another emitter's head.
                2 => {
                    let st = *flora.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a stand in flower");
                    let other = *flora
                        .view()
                        .stands
                        .iter()
                        .find(|s| s.site != st.site && beacon_over(&before, s.site).is_some())
                        .expect("fixture: another emitter");
                    commit(&mut world, &mut flora, &[(st.site.x, st.site.y, st.site.z, Material::Air)]);
                    commit(&mut world, &mut flora, &[(other.site.x, TH - 3, other.site.z, Material::Rock)]);
                    let fresh = read(&mut cached, &world, &flora.view(), &what);
                    assert!(beacon_over(&fresh, st.site).is_none(), "fixture {what}: the dug flower is gone");
                }
                // The vine's root dug out: the vine and its blooms go.
                3 => {
                    assert!(flora.view().cover.vines().iter().any(|v| v.root == root), "fixture: the vine stands");
                    commit(&mut world, &mut flora, &[(root.x, root.y, root.z, Material::Air)]);
                    assert!(flora.view().cover.vines().iter().all(|v| v.root != root), "fixture {what}: the vine went with its root");
                    read(&mut cached, &world, &flora.view(), &what);
                }
                // A flower emptied (dormant), a rock built over it while dormant, then plant
                // steps until it flowers again under its new sky.
                4 => {
                    // Exclude the rock placed over another emitter in edit 2 as well.
                    let st = *flora.view().stands.iter().find(|s| {
                        s.nectar > 0.0 && !(s.site.x < 5 && s.site.z < 5)
                            && !world.view().material_at(i64::from(s.site.x), TH - 3, s.site.z).is_solid()
                    }).expect("fixture: a stand in flower outside the roof");
                    // A consumer's take is read on the next fauna tick (within one tick the
                    // list is frozen); that tick is one with no plant step, dated far from
                    // the real ticks that follow.
                    let _ = flora.take_stand_nectar(st.site, 1e9);
                    let fresh = read(&mut cached, &world, &FloraView { tick: u64::MAX, ..flora.view() }, &format!("{what}: emptied"));
                    assert!(beacon_over(&fresh, st.site).is_none(), "fixture {what}: the emptied flower is dormant");
                    let open = world.view().sky_visibility(i64::from(st.site.x), st.site.y, st.site.z);
                    commit(&mut world, &mut flora, &[(st.site.x, TH - 2, st.site.z, Material::Rock)]);
                    let shut = world.view().sky_visibility(i64::from(st.site.x), st.site.y, st.site.z);
                    assert!(shut < open, "fixture: the rock shades the dormant flower");
                    read(&mut cached, &world, &FloraView { tick: u64::MAX - 1, ..flora.view() }, &format!("{what}: shaded while dormant"));
                    let mut back = false;
                    for t in 0..12 * STEP_EVERY {
                        tick(&mut world, &mut flora);
                        let fresh = read(&mut cached, &world, &flora.view(), &format!("{what}: plant tick {t}"));
                        if beacon_over(&fresh, st.site).is_some() {
                            back = true;
                            break;
                        }
                    }
                    assert!(back, "fixture {what}: the shaded flower flowers again");
                }
                // The pillar across both seams dug away again, top first: sky opens to the
                // corner glowcap.
                _ => {
                    let corner = Site { x: TW - 1, y: TSY, z: TD - 1 };
                    let was = beacon_over(&before, corner).expect("fixture: the corner glowcap is a beacon");
                    for y in (TSY + 2..TSY + 8).rev() {
                        let cells: Vec<_> = [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().map(|(x, z)| (x, y, z, Material::Air)).collect();
                        commit(&mut world, &mut flora, &cells);
                    }
                    let fresh = read(&mut cached, &world, &flora.view(), &what);
                    let now = beacon_over(&fresh, corner).expect("the corner glowcap stays a beacon");
                    assert!(now.sky > was.sky, "fixture {what}: the pillar's removal opens the corner glowcap's sky ({} -> {})", was.sky, now.sky);
                }
            }
            let after = read(&mut cached, &world, &flora.view(), &format!("{what}: read again"));
            assert_ne!(listed(&before), listed(&after), "fixture {what}: the edit changed what a build gives");
            tick(&mut world, &mut flora);
            before = read(&mut cached, &world, &flora.view(), &format!("{what}, the next plant step"));
        }
        eprintln!("seed {seed} slices {slices}: {} full, {} listed, {} whole, {} sky reads", cached.full, cached.listed, cached.whole, cached.sky_reads);
    }
}

/// **A reader behind the journal, or across a load or a clone, still reads a build.** Thirty
/// single-cell commits (each closes a journal epoch, past what the journal keeps), then a
/// terrain and plant edit followed by a save and load of the plants, then one followed by a
/// clone of the world and the plants.
#[test]
fn beacons_behind_the_journal_or_across_a_load_read_a_full_build() {
    for slices in [1u32, 5] {
        let (mut world, mut flora, _) = torus_scene(31, slices);
        let mut cached = Beacons::default();
        let before = read(&mut cached, &world, &flora.view(), "start");
        let cursor = flora.view().touch_cursor();
        for k in 0..30u32 {
            let (x, z) = (k % TW, (k * 7 + k / TW) % TD);
            // Every surface commit excavates a face (a dig its own, a fill the one it covers).
            commit(&mut world, &mut flora, &[(x, TH - 2 - k % 3, z, Material::Rock)]);
            let solid = world.view().is_solid(i64::from(x), TSY, z);
            commit(&mut world, &mut flora, &[(x, TSY, z, if solid { Material::Air } else { Material::Soil })]);
        }
        assert!(flora.view().touched_since(cursor).is_none(), "fixture slices {slices}: thirty edits outrun the journal");
        let after = read(&mut cached, &world, &flora.view(), &format!("slices {slices}: thirty edits"));
        assert_ne!(listed(&before), listed(&after), "fixture: the edits changed the beacons");

        let st = *flora.view().stands.iter().find(|s| beacon_over(&after, s.site).is_some()).expect("fixture: an emitter");
        commit(&mut world, &mut flora, &[(st.site.x, st.site.y, st.site.z, Material::Air)]);
        commit(&mut world, &mut flora, &[(TW - 1, TH - 1, TD - 1, Material::Rock)]);
        let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
        flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("the plants load");
        let config = flora.config().clone();
        flora.replace_config(config).expect("the same config");
        let loaded = read(&mut cached, &world, &flora.view(), &format!("slices {slices}: edits then a load"));
        assert!(beacon_over(&loaded, st.site).is_none(), "fixture: the dug emitter is gone");

        let st = *flora.view().stands.iter().find(|s| beacon_over(&loaded, s.site).is_some()).expect("fixture: an emitter");
        flora.fell_stand(st.id).unwrap();
        commit(&mut world, &mut flora, &[(0, TH - 1, 0, Material::Rock)]);
        (world, flora) = (world.clone(), flora.clone());
        let cloned = read(&mut cached, &world, &flora.view(), &format!("slices {slices}: edits then a clone"));
        assert!(beacon_over(&cloned, st.site).is_none(), "fixture: the felled emitter is gone");
        tick(&mut world, &mut flora);
        read(&mut cached, &world, &flora.view(), &format!("slices {slices}: the plant step after the clone"));
    }
}

/// **No edit, no new work**: after a terrain and plant edit has been read, reads on later
/// ticks with nothing new neither build whole nor read a sky, a stand, a bloom or a cell again.
#[test]
fn reads_after_an_edit_with_nothing_new_do_no_beacon_work() {
    for slices in [1u32, 5] {
        let (mut world, mut flora, _) = torus_scene(37, slices);
        for _ in 0..STEP_EVERY {
            tick(&mut world, &mut flora);
        }
        let mut cached = Beacons::default();
        read(&mut cached, &world, &flora.view(), "start");
        let st = *flora.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a stand in flower");
        commit(&mut world, &mut flora, &[(st.site.x, TH - 2, st.site.z, Material::Rock), (0, TH - 1, 0, Material::Rock)]);
        let tick0 = flora.view().tick;
        read(&mut cached, &world, &FloraView { tick: tick0, ..flora.view() }, "the edit");
        let work = |b: &Beacons| (b.full, b.sky_reads, b.sky_candidates, b.patched_cells, b.afresh, b.blooms);
        let done = work(&cached);
        for k in 1..=3 {
            read(&mut cached, &world, &FloraView { tick: tick0 + k, ..flora.view() }, &format!("quiet read {k}"));
            assert_eq!(work(&cached), done, "slices {slices}: quiet read {k} did work (full, sky reads, sky candidates, cells, stands afresh, blooms)");
        }
    }
}
