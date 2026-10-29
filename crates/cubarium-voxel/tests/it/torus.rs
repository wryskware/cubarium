//! **WRAP-CORE's implementer checks**: a square world that wraps in `x` and `z`
//! (`design/wrap-both-ways-plan-2026-10-23.md` §1, §2.2–2.4, §5.1 CORE). The flag and its save
//! rules; water across the `z` seam, conserved across both seams and the corner; a world rolled
//! across both seams stepping to the rolled result (water to rounding, the sky bit for bit); a
//! lake on the seam settling level, sleeping like awake water does; a dig straddling both seams.
//!
//! Small bedrock fixtures from `cubarium_voxel::fixture` (no pores: nothing soaks in), a few
//! hundred ticks at most. Oracles: conservation, symmetry, translation, and the same world with
//! sleeping off; no tuned number is asserted.

use cubarium_voxel::edit_log::{Edit, SkyCone};
use cubarium_voxel::fixture::{self, Bowl};
use cubarium_voxel::registry::toml::Value;
use cubarium_voxel::{CellEdit, Command, Config, Material, TORUS_MIN_DEPTH, Topology, World};

/// Water in column `(x, z)`, cells.
fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

fn free_total(w: &World) -> f64 {
    w.view().free.iter().sum()
}

/// The top of the water standing in column `(x, z)` over its bedrock, cells above `y = 0`:
/// the first air row plus the column's water (a settled stack).
fn surface(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    let floor = (0..w.config().height).find(|&y| !v.material_at(x, y, z).is_solid()).unwrap();
    f64::from(floor) + column(w, x, z)
}

#[test]
fn the_flag_defaults_to_ring_reads_from_toml_and_a_ring_writes_no_key() {
    assert_eq!(Config::default().topology, Topology::Ring);
    let t: Config = toml::from_str("depth = 8\ntopology = \"torus\"\n").unwrap();
    assert_eq!(t.topology, Topology::Torus);
    let mut table = toml::Table::new();
    table.insert("topology".into(), Value::String("torus".into()));
    table.insert("depth".into(), Value::Integer(16));
    assert_eq!(cubarium_voxel::world_config_from_table(table).unwrap().topology, Topology::Torus);

    // A ring's config writes no key, so its TOML and its save's document are what they were.
    let ring = toml::to_string(&Config::default()).unwrap();
    assert!(!ring.contains("topology"), "{ring}");
    let doc = cubarium_voxel::savedoc::to_doc(&Config::default());
    assert!(!doc.windows(8).any(|w| w == b"topology"), "a ring's save document names a topology");
    assert!(toml::to_string(&t).unwrap().contains("topology = \"torus\""));

    // The registry sets it by path (`--set world.topology=torus`) and back.
    let reg = cubarium_voxel::registry::world();
    let mut c = Config { depth: 8, ..Config::default() };
    reg.set(&mut c, "world.topology", Value::String("torus".into())).unwrap();
    assert_eq!(c.topology, Topology::Torus);
    reg.set(&mut c, "world.topology", Value::String("ring".into())).unwrap();
    assert_eq!(c.topology, Topology::Ring);
    assert!(reg.row_for("world.topology").is_some());
}

#[test]
fn a_torus_needs_the_minimum_depth_and_a_ring_does_not() {
    let shallow = fixture::torus(8, 8, TORUS_MIN_DEPTH - 1);
    assert!(shallow.validate().is_err());
    fixture::torus(8, 8, TORUS_MIN_DEPTH).validate().unwrap();
    fixture::ring(8, 8, 1).validate().unwrap();
}

#[test]
fn a_ring_save_names_no_topology_and_a_torus_save_keeps_its_own() {
    let mut ring = fixture::flat(fixture::ring(8, 8, 6), 1);
    fixture::pour(&mut ring, 3, 2, 1.5);
    let bytes = ring.save();
    let back = World::load(&bytes).unwrap();
    assert_eq!(back.config().topology, Topology::Ring);
    assert_eq!(back, ring);

    let mut torus = fixture::flat(fixture::torus(8, 8, 6), 1);
    fixture::pour(&mut torus, 3, 5, 1.5);
    torus.step_with(1);
    let back = World::load(&torus.save()).unwrap();
    assert_eq!(back.config().topology, Topology::Torus, "a torus loads as a torus");
    assert_eq!(back, torus);
}

/// Water poured into row 0 of a flat torus spreads across the seam into the last row exactly as
/// it spreads into row 1, by symmetry; on the ring twin the last row is the far side of the
/// world and gets less.
#[test]
fn water_crosses_the_z_seam_as_it_crosses_any_face() {
    let (w, h, d) = (6, 10, 12);
    let mut torus = fixture::flat(fixture::torus(w, h, d), 1);
    let mut ring = fixture::flat(fixture::ring(w, h, d), 1);
    for world in [&mut torus, &mut ring] {
        for x in 0..i64::from(w) {
            fixture::pour(world, x, 0, 3.0);
        }
    }
    let total = free_total(&torus);
    for _ in 0..6 {
        torus.step_with(1);
        ring.step_with(1);
    }
    let (near, across) = (column(&torus, 2, 1), column(&torus, 2, d - 1));
    assert!(across > 1e-3, "nothing crossed the seam: {across}");
    assert!((near - across).abs() <= 1e-9 * total, "row 1 {near} against row {} {across}", d - 1);
    assert!(column(&ring, 2, d - 1) < 0.5 * column(&ring, 2, 1), "the ring's back row is the far side");
    assert!(torus.view().water_residual().abs() < 1e-9);
}

/// A bowl centred on the corner of both seams, fed off-centre so its water runs across the `x`
/// seam, the `z` seam and the corner to the bottom: the ledger closes every tick.
#[test]
fn water_is_conserved_across_both_seams_and_the_corner() {
    let (w, h, d) = (12, 12, 12);
    let bowl = Bowl { centre: (0, 0), radius: 5.0, floor: 1, rim: 7 };
    let mut world = fixture::bowl(fixture::torus(w, h, d), bowl);
    fixture::pour(&mut world, 10, 11, 4.0);
    fixture::pour(&mut world, 2, 9, 3.0);
    fixture::pour(&mut world, 9, 2, 3.0);
    let before = world.view().stored_m3();
    for tick in 0..120 {
        world.step_with(2);
        let r = world.view().water_residual();
        assert!(r.abs() < 1e-9 * before, "tick {tick}: residual {r}");
    }
    assert!(column(&world, 0, 0) > 0.5, "water never reached the bowl's bottom across the seams");
    for (x, z) in [(11, 11), (11, 0), (0, 11)] {
        assert!(column(&world, x, z) > 0.0, "the bottom's neighbour ({x}, {z}) across a seam is dry");
    }
}

/// A torus rolled by whole columns across both seams steps to the rolled result: the water to
/// rounding (sums may run in another order), every face's sky exactly.
#[test]
fn a_rolled_torus_steps_to_the_rolled_world() {
    let (w, h, d) = (10, 12, 14);
    let bowl = Bowl { centre: (0, 0), radius: 6.0, floor: 1, rim: 8 };
    let mut a = fixture::bowl(fixture::torus(w, h, d), bowl);
    // A pillar near the seam, so the sky has something to see.
    let pillar: Vec<CellEdit> = (1..10).map(|y| CellEdit { x: 9, y, z: 1, material: Material::Bedrock }).collect();
    a.apply_batch(&pillar);
    fixture::pour(&mut a, 8, 12, 4.0);
    fixture::pour(&mut a, 2, 3, 2.0);
    let (dx, dz) = (3, 5);
    let mut b = fixture::rolled(&a, dx, dz);
    let c = a.config().clone();
    for (i, &m) in a.view().material.iter().enumerate() {
        assert_eq!(b.view().material[fixture::rolled_index(&c, i, dx, dz)], m);
    }
    for _ in 0..40 {
        a.step_with(1);
        b.step_with(1);
    }
    let total = free_total(&a);
    let (fa, fb) = (a.view().free.to_vec(), b.view().free.to_vec());
    let worst = (0..c.cells()).map(|i| (fa[i] - fb[fixture::rolled_index(&c, i, dx, dz)]).abs()).fold(0.0, f64::max);
    assert!(worst <= 1e-9 * total.max(1.0), "the rolled water differs by {worst} cells");
    let (va, vb) = (a.view(), b.view());
    for z in 0..d {
        for x in 0..w {
            for y in 0..h - 1 {
                let (rx, rz) = c.wrap().step(x, z, dx, dz).unwrap();
                let (sa, sb) = (va.sky_visibility(i64::from(x), y, z), vb.sky_visibility(i64::from(rx), y, rz));
                assert_eq!(sa.to_bits(), sb.to_bits(), "face ({x}, {y}, {z}): {sa} against {sb}");
            }
        }
    }
}

/// On a torus a ray leaves only through the top: a face beside a wall that runs along the seam
/// row sees it through the seam, where a ring's ray escapes through its back.
#[test]
fn a_torus_ray_leaves_only_through_the_top() {
    let (w, h, d) = (16, 12, 16);
    let wall = |c: Config| {
        let mut world = fixture::flat(c, 0);
        let cells: Vec<CellEdit> = (0..w as i64)
            .flat_map(|x| (1..h - 1).map(move |y| CellEdit { x, y, z: d - 1, material: Material::Bedrock }))
            .collect();
        world.apply_batch(&cells);
        world
    };
    let (torus, ring) = (wall(fixture::torus(w, h, d)), wall(fixture::ring(w, h, d)));
    // Face (5, 0, 0): its -z rays meet the wall across the seam on the torus; the ring's leave
    // through the front at z < 0.
    let (st, sr) = (torus.view().sky_visibility(5, 0, 0), ring.view().sky_visibility(5, 0, 0));
    assert!(st < sr, "the torus face sees the wall across the seam: {st} against the ring's {sr}");
    // And beside it on row 1 the wall is one row away on both, so both see it.
    assert!(torus.view().sky_visibility(5, 0, d - 2) < 1.0 && ring.view().sky_visibility(5, 0, d - 2) < 1.0);
}

/// A lake whose basin straddles the `z` seam settles to one level across it, sleeps, and after
/// a shower ends where the same lake awake ends.
#[test]
fn a_lake_on_the_seam_levels_and_sleeps_like_awake_water() {
    let (w, h, d) = (8, 10, 16);
    let bowl = Bowl { centre: (4, 0), radius: 6.0, floor: 1, rim: 7 };
    let build = |sleep: bool| {
        let mut c = fixture::torus(w, h, d);
        // This seam oracle uses its own head resolution, independent of default tuning.
        c.free_flow_deadband = 1.0 / (1u64 << 20) as f64;
        c.water_sleep.enabled = sleep;
        let mut world = fixture::bowl(c, bowl);
        fixture::pour(&mut world, 4, 1, 6.0);
        fixture::pour(&mut world, 4, d - 1, 6.0);
        world
    };
    let (mut on, mut off) = (build(true), build(false));
    // 24 s: the pour's slosh has damped out (the same bowl off the seam settles alike).
    for _ in 0..480 {
        on.step_with(1);
        off.step_with(1);
    }
    // One level across the seam: every column holding more than a film stands at the same top.
    let lake: Vec<(i64, u32)> =
        (0..w as i64).flat_map(|x| (0..d).map(move |z| (x, z))).filter(|&(x, z)| column(&off, x, z) > 0.05).collect();
    assert!(lake.iter().any(|&(_, z)| z == 0) && lake.iter().any(|&(_, z)| z == d - 1), "the lake does not straddle the seam");
    let tops: Vec<f64> = lake.iter().map(|&(x, z)| surface(&off, x, z)).collect();
    let (lo, hi) = tops.iter().fold((f64::MAX, f64::MIN), |(a, b), &t| (a.min(t), b.max(t)));
    assert!(hi - lo < 1e-4, "the seam lake is not level: {lo}..{hi}");
    let s0 = on.water_sleep_stats();
    for _ in 0..20 {
        on.step_with(1);
        off.step_with(1);
    }
    let s1 = on.water_sleep_stats();
    assert!(s1.asleep > s0.asleep, "the settled seam lake never slept");
    // A shower over both; the sleeping lake ends where the awake one does.
    let pulse = 0.3 * f64::from(w * d) * on.config().cell_area() * on.config().voxel_m;
    for world in [&mut on, &mut off] {
        assert!(world.apply(Command::RainPulse { volume_m3: pulse }) > 0.0);
    }
    for _ in 0..120 {
        on.step_with(1);
        off.step_with(1);
    }
    for &(x, z) in &lake {
        let (a, b) = (surface(&on, x, z), surface(&off, x, z));
        assert!((a - b).abs() < 2e-3, "column ({x}, {z}): {a} asleep against {b} awake");
    }
    assert!(on.view().water_residual().abs() < 1e-9 && off.view().water_residual().abs() < 1e-9);
}

/// A 2 × 2 × 2 pit dug at the corner of both seams: one batch of eight cells, every face whose
/// sky it changed is in the batch's sky cone and touched by its rays, the world's sky memo
/// follows it, and water poured into it lies level across the corner.
#[test]
fn a_dig_straddling_both_seams_is_one_batch_and_the_sky_follows_it() {
    let (w, h, d) = (10, 10, 10);
    let mut world = fixture::flat(fixture::torus(w, h, d), 4);
    // A few pillars, so faces see each other.
    let mut edits: Vec<CellEdit> = Vec::new();
    for (x, z) in [(1, 1), (8, 8), (2, 8), (8, 2)] {
        edits.extend((5..8).map(|y| CellEdit { x, y, z, material: Material::Bedrock }));
    }
    world.apply_batch(&edits);
    let c = world.config().clone();
    let direct = |w: &World, x: u32, y: u32, z: u32| {
        // An `x` a lap away bypasses the memo; on a torus it marches the same cells.
        w.view().sky_visibility(i64::from(x) + i64::from(c.width), y, z)
    };
    let mut before = Vec::new();
    for i in 0..c.cells() {
        let (x, y, z) = c.coords(i);
        before.push(direct(&world, x, y, z));
        let _ = world.view().sky_visibility(i64::from(x), y, z); // fill the memo
    }
    let pit: Vec<(i64, u32, u32)> =
        [9i64, 10].iter().flat_map(|&x| [9u32, 0].into_iter().flat_map(move |z| [3u32, 4].into_iter().map(move |y| (x, y, z)))).collect();
    let dig: Vec<CellEdit> = pit.iter().map(|&(x, y, z)| CellEdit { x, y, z, material: Material::Air }).collect();
    let committed = world.apply_batch(&dig);
    assert_eq!(committed.changed, 8);
    let log: Vec<Edit> = pit
        .iter()
        .map(|&(x, y, z)| Edit { cell: c.index(x, y, z) as u32, was: Material::Bedrock, now: Material::Air, version: 0 })
        .collect();
    let mut cells: Vec<u32> = log.iter().map(|e| e.cell).collect();
    cells.sort_unstable();
    let cone = SkyCone::of(&c, &log);
    let view = world.view();
    let mut changed = 0;
    for i in 0..c.cells() {
        let (x, y, z) = c.coords(i);
        let now = direct(&world, x, y, z);
        if now.to_bits() != before[i].to_bits() {
            changed += 1;
            assert!(cone.contains(i64::from(x), y, z), "face ({x}, {y}, {z}) changed outside the cone");
            assert!(view.sky_rays_touch_in(i64::from(x), y, z, &cells, &[3, 4], Some(&cone)), "face ({x}, {y}, {z}) changed untouched");
        }
        assert_eq!(view.sky_visibility(i64::from(x), y, z).to_bits(), now.to_bits(), "the memo kept face ({x}, {y}, {z})");
    }
    assert!(changed > 0, "the dig changed no face's sky");

    fixture::pour(&mut world, 0, 0, 2.0);
    // 20 s: a pit this small sloshes a while (the same pit off the seam settles alike).
    for _ in 0..400 {
        world.step_with(1);
    }
    let pit_cols = [(9i64, 9u32), (0, 9), (9, 0), (0, 0)];
    let held: Vec<f64> = pit_cols.iter().map(|&(x, z)| column(&world, x, z)).collect();
    let sum: f64 = held.iter().sum();
    assert!((sum - 2.0).abs() < 1e-9, "the pit holds {sum} of 2 cells");
    for (k, &v) in held.iter().enumerate() {
        assert!((v - 0.5).abs() < 1e-4, "pit column {:?} holds {v}", pit_cols[k]);
    }
}

/// Water under a roof (the local exchange, not the pipes) runs along a tunnel that crosses the
/// `z` seam, and the same tunnel rolled off the seam carries the same water.
#[test]
fn a_roofed_tunnel_carries_water_across_the_seam() {
    let (w, h, d) = (6, 12, 12);
    let mut world = fixture::flat(fixture::torus(w, h, d), 8);
    // The tunnel: rows 2–3 under rock, along z from 9 round the seam to 2, with a shaft at
    // z = 9 open to the sky.
    let mut air: Vec<CellEdit> = Vec::new();
    for z in [9u32, 10, 11, 0, 1, 2] {
        for y in 2..=3 {
            air.push(CellEdit { x: 2, y, z, material: Material::Air });
        }
    }
    air.extend((4..=8).map(|y| CellEdit { x: 2, y, z: 9, material: Material::Air }));
    world.apply_batch(&air);
    fixture::pour(&mut world, 2, 9, 3.0);
    let mut rolled = fixture::rolled(&world, 1, 4);
    let total = free_total(&world);
    for tick in 0..200 {
        world.step_with(1);
        rolled.step_with(1);
        assert!(world.view().water_residual().abs() < 1e-9 * total.max(1.0), "tick {tick}");
    }
    assert!(column(&world, 2, 1) > 0.1, "no water reached the tunnel's far side across the seam");
    let c = world.config().clone();
    let (fa, fb) = (world.view().free.to_vec(), rolled.view().free.to_vec());
    let worst = (0..c.cells()).map(|i| (fa[i] - fb[fixture::rolled_index(&c, i, 1, 4)]).abs()).fold(0.0, f64::max);
    assert!(worst <= 1e-9 * total, "the rolled tunnel's water differs by {worst} cells");
}
