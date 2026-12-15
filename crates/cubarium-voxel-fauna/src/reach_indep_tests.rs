//! **REACH-INDEX, independent tests: the animals choose the same.** The plants' crown reach
//! index now keeps crowns in reusable slots edited in place; a full rebuild puts every crown in
//! the slot of its dense index. The fauna read the index through `FloraView::stands_near`
//! (grazing mouths, crown perches, glides, the live grid), where ties, first matches and sums
//! follow the order of the stands it yields. The requirement is that they behave exactly as
//! before; there is no old code path to run beside the new one, so the expectation is a law:
//! a world stepped with the index rebuilt whole before every animal step equals the same world
//! stepped with it kept incrementally, body for body and stand for stand, while plant births,
//! deaths and commands move the slots out of dense order.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};

const V: f64 = 0.25;
const E: u32 = 8;

/// splitmix64: the test's own keyed randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A wet soil plain, two cells deep, under a midday sky; a keyed mix of plants on about two
/// columns in three (fast donors, so the plant steps germinate as well as kill); and a roster
/// of the stand readers: browsers, lanternjaws, capgnawers, a loftstrider, bellwings,
/// seedporters and Veilhounds, each lineage always active, one browser cropping and the rest on heuristics.
fn scene() -> (World, Flora, Fauna) {
    let (width, depth) = (28u32, 12u32);
    let mut world = World::empty(VoxelConfig {
        width,
        height: 14,
        depth,
        voxel_m: V,
        seed: 9,
        rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { start_hour: 11.0, ..Default::default() },
        ..VoxelConfig::default()
    });
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.8 * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FloraConfig::for_voxel_size(V).drop_seeds_checked_each_tick();
    (fc.step_every, fc.plant_slices, fc.plant_slice_tile) = (E, 4, 4);
    for s in Species::ALL {
        fc.species_mut(s).propagule_rate = 3.0;
        fc.species_mut(s).reserve_cap = 40.0;
    }
    let mut flora = Flora::new(fc);
    let mut rng = Rng(0xFA17);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            if rng.below(3) == 0 {
                continue;
            }
            let species = Species::ALL[rng.below(Species::ALL.len() as u64) as usize];
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            if species == Species::Glowcap {
                let site = cubarium_voxel_flora::Site { x: x as u32, y: 2, z };
                let mass = flora.config().mycelium.troop_min_kg;
                flora.seed_troop(&world, site, mass, mass).unwrap();
            } else {
                flora.apply(&world, FloraCommand::Seed { x, z, species, wood });
            }
        }
    }
    let mut config = FaunaConfig::default();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(config);
    let roster = [
        (Founder::Browser, 5),
        (Founder::Lanternjaw, 2),
        (Founder::Capgnawer, 2),
        (Founder::Loftstrider, 2),
        (Founder::Bellwing, 8),
        (Founder::Seedporter, 3),
        (Founder::Chorister, 3),
    ];
    for (f, n) in roster {
        for _ in 0..n {
            let (x, z) = (rng.below(u64::from(width)) as i64, rng.below(u64::from(depth)) as u32);
            // Fungal bites no longer exercise the stand index. Put a hungry
            // browser on turf so the foliage check still exercises it.
            let reserve = if f == Founder::Browser {
                let species = Species::Springturf;
                let wood = flora.config().species(species).wood_max;
                flora.apply(&world, FloraCommand::Clear { x, z });
                assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }));
                0.3
            } else {
                0.6
            };
            let stores = StartingStores { body: 0.8, reserve };
            fauna.apply(&world, Command::IntroduceFounder { x, z, founder: f, stores, heading_rad: 0.7 * x as f64 });
        }
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    assert!(ids.len() >= 20, "fixture: {} bodies", ids.len());
    // Keep one browser cropping even when a predator is nearby.
    let cropper = ids.iter().find(|(_, f)| *f == Founder::Browser).unwrap().0;
    for (id, f) in ids {
        if id == cropper {
            let crop = crate::Actions { feed: 1.0, ..crate::Actions::REST };
            assert!(fauna.set_controller(id, Box::new(crate::Scripted::new(vec![crop]))));
            continue;
        }
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
    }
    (world, flora, fauna)
}

/// Tick `t`'s outside edits, the same in both arms: from the first clock on, a flooded patch
/// every third tick (its stands drown on their slices' steps), and every fifth tick a cleared
/// column and a seeded one (commands, which refresh the crowns with no edit log).
fn churn(t: u64, worlds: [&mut World; 2], floras: [&mut Flora; 2], rng: &mut Rng) {
    let c = worlds[0].config().clone();
    let mut col = || (rng.below(u64::from(c.width)) as i64, rng.below(u64::from(c.depth)) as u32);
    let [wa, wb] = worlds;
    let [fa, fb] = floras;
    if t >= u64::from(E) && t % 3 == 0 {
        let (x0, z0) = col();
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, z) = ((x0 + dx).rem_euclid(i64::from(c.width)), (z0 + dz) % c.depth);
            for y in 3..=8 {
                let cmd = WorldCommand::AddWater { x, y, z, volume_m3: c.voxel_volume() };
                wa.apply(cmd.clone());
                wb.apply(cmd);
            }
        }
    }
    if t % 5 == 0 {
        let ((cx, cz), (sx, sz)) = (col(), col());
        let species = Species::ALL[(t / 5) as usize % Species::ALL.len()];
        let wood = fa.config().species(species).wood_max * 0.5;
        for (f, w) in [(&mut *fa, &*wa), (&mut *fb, &*wb)] {
            f.apply(w, FloraCommand::Clear { x: cx, z: cz });
            f.apply(w, FloraCommand::Seed { x: sx, z: sz, species, wood });
        }
    }
}

/// **The animals choose the same whatever slots the crowns sit in**: arm A keeps the reach
/// index incrementally; arm B rebuilds it whole (dense slots) after every plant step and
/// command, just before the animals read it. After every tick the animal layers' saves are the
/// same bytes and the plant layers hold the same stands and ground.
#[test]
fn the_animals_step_the_same_with_the_reach_index_rebuilt_whole_before_every_read() {
    let (mut wa, mut fa, mut aa) = scene();
    let (mut wb, mut fb, mut ab) = scene();
    assert!(aa.save() == ab.save(), "fixture: twins");
    let mut rng = Rng(5);
    let (mut out_of_order, mut churned) = (0, 0);
    for t in 0..5 * u64::from(E) {
        churn(t, [&mut wa, &mut wb], [&mut fa, &mut fb], &mut rng);
        let before = fa.view().stands.len();
        wa.step();
        wb.step();
        fa.step_clocked(&mut wa, 1);
        fb.step_clocked(&mut wb, 1);
        churned += usize::from(fa.view().stands.len() != before);
        // The arms differ where it matters: A's slots out of dense order when the animals read.
        out_of_order += usize::from(!fa.reach_slots_dense());
        assert!(fb.rebuild_reach_whole().is_some(), "tick {t}: B's index is current before the animals read it");
        assert!(fb.reach_slots_dense());
        aa.step_with(&wa, &mut fa, 1);
        ab.step_with(&wb, &mut fb, 1);
        assert!(aa.save() == ab.save(), "tick {t}: the animal layers differ between the kept and the rebuilt index");
        assert!(fa.view().stands == fb.view().stands, "tick {t}: the stands differ");
        assert!(fa.view().ground == fb.view().ground, "tick {t}: the ground differs");
    }
    // Not vacuous: plant births and deaths moved the list, slots were out of dense order at
    // the animals' reads, the animals ate from the stands and most are still alive.
    assert!(churned >= 5, "the stand list changed on {churned} ticks");
    assert!(out_of_order >= 5, "reads with A's slots out of dense order: {out_of_order}");
    let taken: f64 = fa.view().ledger.foliage_taken.iter().sum();
    assert!(taken > 0.0, "no animal took foliage from a stand");
    assert!(aa.animals().len() >= 15, "{} bodies left", aa.animals().len());
}
