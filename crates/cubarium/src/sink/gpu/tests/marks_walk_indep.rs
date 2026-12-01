//! MARKS-INDEP: **the encoder's film schedule on a live plant layer**, through the snapshot
//! path the app uses (the copier's descriptions, the plant step's own change list).
//!
//! Two encoders take the same snapshots: one with the film schedule, one walking every moving
//! film mark every version as main did ([`Encoder::set_film_every`]); their packets must be
//! equal record for record after every version. Beside them, the journal's promise the
//! schedule leans on is checked directly: on a version whose description lists sites (not
//! whole, not `ground_all`), every ground site it does not list holds the film it held at the
//! last version (to the bit), so the target a moving mark was last read at is its target still.
//! And twice, after a step of `k = 1` (every mark at its target), the encoder's marks are what a
//! fresh encoder's whole encode of the same snapshot draws. The world is two small ponds on a
//! spread plant step with fast film rates set here: film founded, growing, spreading,
//! grazed, littered on, one pond drained (its film dies out) and flooded again, a rim dug, a
//! copier reset, an editor command, a slow consumer that misses versions, and an uneven frame
//! clock.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use super::super::*;
use super::*;

/// A pond `x` 3..=14, `z` 1..=6 inside a rock rim one voxel high on a soil plain (soil
/// `y` 1..=2, the support faces at `y = 2`), a tenth of a metre of water in it; the day clock
/// off. 0.25 m a voxel (a baked model size).
fn pond_world() -> World {
    let config = WorldConfig {
        width: 20,
        height: 8,
        depth: 9,
        voxel_m: 0.25,
        seed: 11,
        rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..WorldConfig::default()
    };
    let mut world = World::empty(config);
    for z in 0..9u32 {
        for x in 0..20i64 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    // The pond's floor is rock, so its water stands instead of soaking away.
    for z in 1..=6u32 {
        for x in 3..=14i64 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    // A rock rim, and a wall across it at `x = 11` (the east basin keeps its water when the
    // west one is drained).
    for z in 0..=7u32 {
        for x in 2..=15i64 {
            if z == 0 || z == 7 || x == 2 || x == 15 || x == 11 {
                world.apply(WorldCommand::SetMaterial { x, y: 3, z, material: Material::Rock });
            }
        }
    }
    let cell = world.config().voxel_volume();
    for z in 1..=6u32 {
        for x in (3..=14i64).filter(|&x| x != 11) {
            world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: 0.4 * cell });
        }
    }
    world
}

fn film_of(snap: &PackSnapshot) -> BTreeMap<Site, u64> {
    let (_, f, _) = snap.scene_views();
    f.ground.iter().map(|g| (g.site, g.film.to_bits())).collect()
}

/// What the receiver draws of the marks, by cell: the word without its style index, and the
/// style's key.
fn marks_of(i: &FeedImage) -> Vec<(u32, u32, Option<StyleKey>)> {
    let mut v: Vec<(u32, u32, Option<StyleKey>)> = i
        .marks
        .iter()
        .map(|(&c, &w)| (c, w & !(0xFF << 16), if mark_part(w) != PART_NONE { i.styles.get(usize::from(mark_a(w))).copied().flatten() } else { None }))
        .collect();
    v.sort_unstable_by_key(|e| e.0);
    v
}

#[test]
fn the_schedule_sends_mains_packets_on_a_live_pond() {
    let mut world = pond_world();
    let cfg = FloraConfig {
        step_every: E,
        plant_slices: 20,
        voxel_m: 0.25,
        film_growth_per_s: 0.3,
        film_spread_per_s: 0.05,
        film_dry_death_per_s: 0.6,
        ..FloraConfig::default()
    };
    let mut flora = Flora::new(cfg);
    // Turf on the dry plain round the pond (births and deaths beside the film).
    let turf = flora.config().species(Species::Springturf).wood_max;
    for x in (0..20i64).step_by(3) {
        assert!(flora.apply(&world, Command::Seed { x, z: 8, species: Species::Springturf, wood: turf }));
    }
    assert!(flora.seed_film(&world) > 40, "fixture: the pond's faces are founded with film");
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut a, mut b) = pair(&world, true);
    b.set_film_every(true);
    let (mut feed, mut copier, mut snap) = (FieldFeed::new(pool()), SnapshotCopier::new(0), PackSnapshot::default());
    let (mut ia, mut ib) = (FeedImage::default(), FeedImage::default());
    let mut prev_film: Option<BTreeMap<Site, u64>> = None;
    let (mut sparse, mut listed_versions, mut film_changes) = (0usize, 0usize, 0usize);
    let mut seen_lists = 0usize;
    let mut film_seen = usize::MAX;
    let mut now = 0.0f64;
    let jitter = [0.05, 0.05, 0.0, 0.1, 0.03, 0.15, 0.05, 0.6, 0.05, 1e-6];
    let mut rng = 0x2545_f491u64;
    let mut rand = |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n.max(1)
    };
    let film_sites = |flora: &Flora| -> Vec<Site> { flora.view().ground.iter().filter(|g| g.film > 0.0).map(|g| g.site).collect() };
    for v in 0..640u32 {
        let mut ticks = if v % 7 == 3 { 2 + rand(3) as u32 } else { 1 };
        let mut dt = jitter[v as usize % jitter.len()] * f64::from(ticks);
        match v {
            // Grazing: a consumer takes film off sites (listed by the take).
            100 | 101 | 102 | 180 => {
                let sites = film_sites(&flora);
                for _ in 0..8 {
                    if !sites.is_empty() {
                        let s = sites[rand(sites.len() as u64) as usize];
                        flora.take_film(s, flora.view().film_at(s) * 0.7);
                    }
                }
            }
            // Litter onto film sites.
            150 => {
                for s in film_sites(&flora).into_iter().step_by(5) {
                    flora.deposit(s, Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.05 });
                }
            }
            // Drained: the west basin loses its water (its film dies to litter).
            200 => {
                for z in 1..=6u32 {
                    for x in 3..=10i64 {
                        world.apply(WorldCommand::RemoveWater { x, y: 3, z, volume_m3: 1.0 });
                    }
                }
            }
            // A step of `k = 1` with the world quiet, then a fresh encoder's whole: the same marks.
            250 | 630 => {
                ticks = 0;
                dt = 30.0;
            }
            // Flooded: water back over the west basin, deeper in the east, the film founded
            // again where it is wet (a whole description).
            300 => {
                let cell = world.config().voxel_volume();
                for z in 1..=6u32 {
                    for x in (3..=14i64).filter(|&x| x != 11) {
                        world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: 0.5 * cell });
                    }
                }
                assert!(flora.seed_film(&world) > 40);
            }
            // The rim dug through on the east: the material records move the marks' terrain.
            350 => {
                world.apply(WorldCommand::SetMaterial { x: 15, y: 3, z: 3, material: Material::Air });
            }
            // A load: the copier starts again.
            400 => copier.reset(),
            // An editor command (a whole description).
            450 => {
                flora.apply(&world, Command::Clear { x: 10, z: 3 });
            }
            _ => {}
        }
        // A slow consumer: a fill it never takes, then more ticks, now and then.
        if v % 23 == 11 {
            tick(&mut flora, &mut world);
            copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        }
        for _ in 0..ticks {
            tick(&mut flora, &mut world);
        }
        now += dt;
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        let what = format!("version {v}");
        // The journal's promise: a site the description does not list holds its film.
        let film_now = film_of(&snap);
        let d = snap.flora_changes().expect("filled");
        if let (Some(c), Some(prev)) = (d.changes().filter(|c| !c.ground_all), prev_film.as_ref()) {
            listed_versions += 1;
            seen_lists += c.ground.len();
            let listed: std::collections::BTreeSet<Site> = c.ground.iter().copied().collect();
            let moved: Vec<(Site, Option<u64>, Option<u64>)> = prev
                .keys()
                .chain(film_now.keys())
                .filter(|s| !listed.contains(s))
                .map(|&s| (s, prev.get(&s).copied(), film_now.get(&s).copied()))
                .filter(|(_, p, n)| p.map(f64::from_bits).filter(|f| *f > 0.0) != n.map(f64::from_bits).filter(|f| *f > 0.0))
                .collect();
            assert!(moved.is_empty(), "{what}: film moved on sites the description does not list: {:?}", &moved[..moved.len().min(5)]);
        }
        prev_film = Some(film_now);
        let (material, fields) = snap.take_feed();
        let pa = a.encode_parts(&snap, material.clone(), fields.clone(), now);
        let pb = b.encode_parts(&snap, material, fields, now);
        same(&pa, &pb, &what);
        sparse += usize::from(pa.sparse);
        if pa.sparse {
            film_changes += pa.marks.cells.len();
        }
        if v % 40 == 0 {
            eprintln!("version {v}: {} film sites, sparse {}, {} mark cells", film_sites(&flora).len(), pa.sparse, pa.marks.cells.len());
        }
        film_seen = film_seen.min(film_sites(&flora).len());
        ia.apply(&pa);
        ib.apply(&pb);
        if v == 250 || v == 630 {
            let (view, f, fa) = snap.scene_views();
            let mut fresh = Encoder::new(&encoder_config(&world), models(&world)).unwrap();
            fresh.set_vine_tiles(true);
            let mut want = FeedImage::default();
            want.apply(&fresh.whole(&view, f, fa, FieldDelta::default(), now));
            assert!(marks_of(&ia) == marks_of(&want), "{what}: after a step of k = 1 the marks are a fresh encoder's whole");
        }
    }
    assert!(marks_of(&ia) == marks_of(&ib), "the two images' marks agree");
    eprintln!("sparse {sparse}, listed versions {listed_versions}, sites listed {seen_lists}, mark cells sent sparse {film_changes}, film sites at the end {}", film_sites(&flora).len());
    assert!(sparse > 300, "fixture: most versions follow their description ({sparse})");
    assert!(listed_versions > 200 && seen_lists > 500, "fixture: descriptions listed ground ({listed_versions} versions, {seen_lists} sites)");
    assert!(film_seen > 10, "fixture: film stood in the east basin all along (at least {film_seen} sites)");
    assert!(film_changes > 100, "fixture: marks moved on sparse versions ({film_changes} cells)");
}
