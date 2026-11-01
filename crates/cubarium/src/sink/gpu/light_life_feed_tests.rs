//! RF-LIFE checkpoint 3: the GPU's canopy plane, plant bytes and glow volume
//! (`cubarium_gpu::wgpu_backend::life_feed`) against this module's [`Canopy`] and [`Glow`]
//! on small hand-built inputs. The canopy is built from hand-placed discs exactly as
//! [`Canopy::build`] builds from a stand's layers (each disc over [`Canopy::each_column`],
//! [`Canopy::add`] per column, then the plane written), across both seams and past four
//! steps; the glow from the same emitters and terrain with walls. Transmissions and light
//! are compared within one 8-bit step (float rounding at a rounding boundary), cells
//! exactly. Skips with a printed reason without a GPU.

use cubarium_gpu::wgpu_backend::Gpu;
use cubarium_gpu::wgpu_backend::life_feed::{
    BIT_ALIVE, GlowParams, GpuInstance, KeyLayout, LifeFeed, LifeTiming, ShapeCell, ShapeLib, FULL,
    glow_terrain_counts, pack_anchor, pack_disc, pack_look, split_id,
};
use cubarium_gpu::voxel::VoxelStyle;

use super::*;

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

fn keys() -> KeyLayout {
    KeyLayout {
        materials: 24,
        bands: 4,
        wilt_levels: 5,
        warm: 23,
        lip_material: 22,
    }
}

/// A trunk 3 tall, a 5×5 layer-0 crown at dy 3 and a 3×3 layer-1 crown at dy 4.
fn tree() -> ShapeLib {
    let mut cells: Vec<ShapeCell> = (0..3)
        .map(|dy| ShapeCell {
            offset: [0, dy, 0],
            tag: 0x00,
            material: 1,
            rank: 0,
        })
        .collect();
    for (layer, dy, r) in [(0u8, 3, 2), (1, 4, 1)] {
        for dx in -r..=r {
            for dz in -r..=r {
                cells.push(ShapeCell {
                    offset: [dx, dy, dz],
                    tag: 0x10 | layer,
                    material: 2 + layer,
                    rank: 0,
                });
            }
        }
    }
    let mut lib = ShapeLib::new(keys());
    lib.push(&cells, 4, None).unwrap();
    lib
}

/// A settled stand in slot `slot` at `(x, y, z)` with these discs, each `(cell, t in
/// 1/1024, reach, r2)`, and candle curve `curve`.
fn stand(slot: u32, (x, y, z): (u32, u32, u32), discs: &[(u16, u16, u32, u32)], curve: u32) -> GpuInstance {
    let mut d = [[0u32; 2]; 4];
    for (k, &(cell, t, reach, r2)) in discs.iter().enumerate() {
        d[k] = pack_disc(cell, t, reach, r2);
    }
    let look = pack_look(0, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(0x5EED_0000 + u64::from(slot)),
        anchor: pack_anchor(x, y, z),
        bits: BIT_ALIVE | (slot & 3),
        look: look | look << 8,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        site: x | z << 16,
        emit: curve,
        discs: d,
        ..GpuInstance::default()
    }
}

/// The same discs as [`Canopy`] keeps them.
fn cpu_discs(r: &GpuInstance) -> Vec<Disc> {
    r.discs
        .iter()
        .filter(|d| d[0] & 0xFFFF != 0)
        .map(|d| Disc {
            x: i64::from(r.site & 0xFFFF),
            z: i64::from(r.site >> 16),
            reach: i64::from(d[1] & 0xFFF),
            r2: f64::from(d[1] >> 12),
            cell: i64::from(d[0] & 0xFFFF),
            t: (d[0] >> 16) as f32 / 1024.0,
        })
        .collect()
}

/// Seven stands: two by the x seam, two by the z seam, and four over column (9, 12)
/// drawing nine distinct cells, two of them shared.
fn stands() -> Vec<GpuInstance> {
    vec![
        stand(0, (3, 2, 3), &[(9, 700, 5, 27), (7, 512, 3, 10)], 0),
        stand(1, (30, 2, 22), &[(8, 900, 4, 17)], 0),
        stand(2, (12, 2, 1), &[(11, 300, 2, 5), (6, 800, 4, 16)], 0),
        stand(3, (8, 2, 12), &[(10, 600, 3, 9), (5, 750, 3, 10), (4, 980, 2, 4)], 0),
        stand(4, (10, 2, 13), &[(12, 650, 4, 18), (6, 820, 3, 9), (8, 400, 2, 6), (3, 512, 3, 9)], 0),
        stand(5, (9, 2, 11), &[(7, 333, 2, 5), (5, 900, 2, 8)], 0),
        stand(6, (9, 2, 12), &[(13, 1000, 1, 2)], 0),
    ]
}

/// The CPU canopy over these stands' discs, as [`Canopy::build`] builds it, slot = stand.
fn cpu_canopy(w: u32, d: u32, wrap_z: bool, stands: &[GpuInstance]) -> (Canopy, Vec<u8>) {
    let mut c = Canopy::new(w, d).wrapping_z(wrap_z);
    c.discs = vec![Vec::new(); stands.len()];
    for (k, s) in stands.iter().enumerate() {
        c.slot_of.push(k as u32);
        let discs = cpu_discs(s);
        for disc in &discs {
            let (cell, t) = (disc.cell as u16, disc.t);
            Canopy::each_column(w, d, wrap_z, disc, |col| c.add(col, cell, t));
        }
        c.discs[k] = discs;
    }
    let mut plane = vec![0u8; w as usize * d as usize * CANOPY_STEPS * 4];
    c.write(&mut plane);
    (c, plane)
}

/// The canopy plane and every life cell's plant byte equal the CPU's for hand-placed
/// discs, on a torus and on a ring: cells exactly, transmissions within one step, nibbles
/// within one.
#[test]
fn the_gpu_canopy_and_plant_bytes_equal_the_cpu_canopy() {
    let Some(gpu) = open() else { return };
    let (w, h, d) = (32u32, 16u32, 24u32);
    let lib = tree();
    let stands = stands();
    for wrap_z in [true, false] {
        let mut feed = LifeFeed::new(&gpu, (w, h, d), wrap_z, &lib).unwrap();
        feed.upsert(&stands);
        let mut encoder = gpu.encoder("canopy test");
        feed.record_expand(&gpu, &mut encoder, None).unwrap();
        feed.record_canopy(&gpu, &mut encoder, 0.0, None).unwrap();
        feed.record_plant_bytes(&gpu, &mut encoder).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let plane = feed.read_canopy(&gpu).unwrap();
        let out = feed.read(&gpu).unwrap();
        assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
        let (mut cpu, want) = cpu_canopy(w, d, wrap_z, &stands);
        assert_eq!(plane.len(), want.len());
        let mut merged = 0;
        for col in 0..(w * d) as usize {
            let (x, z) = (col % w as usize, col / w as usize);
            let mut steps = 0;
            for k in 0..CANOPY_STEPS {
                let at = ((z * 2 + k / 2) * w as usize + x) * 8 + (k % 2) * 4;
                let cell = |p: &[u8]| u16::from_le_bytes([p[at], p[at + 1]]);
                let t = |p: &[u8]| i32::from(u16::from_le_bytes([p[at + 2], p[at + 3]]));
                assert_eq!(cell(&plane), cell(&want), "wrap {wrap_z}: column ({x}, {z}) step {k}'s cell");
                assert!((t(&plane) - t(&want)).abs() <= 1, "wrap {wrap_z}: column ({x}, {z}) step {k}");
                steps += usize::from(cell(&want) != 0);
            }
            merged += usize::from(steps == CANOPY_STEPS && cpu.count[col] as usize == CANOPY_STEPS);
        }
        assert!(merged > 0, "some column holds four steps");
        assert!(
            (0..(w * d) as usize).any(|col| {
                let mut cells: Vec<i64> = Vec::new();
                for s in &stands {
                    for disc in cpu_discs(s) {
                        if Canopy::hits(w, d, wrap_z, &disc, col) > 0 {
                            cells.push(disc.cell);
                        }
                    }
                }
                cells.sort_unstable();
                cells.dedup();
                cells.len() > CANOPY_STEPS
            }),
            "some column merges past four steps"
        );
        // The plant bytes: the crown counts from the cells the GPU drew.
        let crowns: Vec<(u32, u32)> = out
            .bin_cells
            .iter()
            .filter(|e| matches!(e[1] & 7, 2 | 3) && e[1] >> 24 == 0)
            .map(|e| {
                let c = out.cells[e[2] as usize][0];
                (c & 4095, c >> 22)
            })
            .collect();
        cpu.count_crowns(crowns.into_iter());
        assert!(!out.bin_cells.is_empty());
        let mut shaded = 0;
        for e in &out.bin_cells {
            let c = out.cells[e[2] as usize];
            let (x, y, z) = (c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22);
            let slot = c[1] & 0x7FFFF;
            let crown = matches!(e[1] & 7, 2 | 3);
            let want = cpu.plant_byte(Some(slot as usize), crown, x, y, z);
            let got = ((e[1] >> 8) & 0xFF) as u8;
            let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 1;
            assert!(
                near(got & 15, want & 15) && near(got >> 4, want >> 4),
                "wrap {wrap_z}: slot {slot}'s cell ({x}, {y}, {z}): byte {got:#04x} against {want:#04x}"
            );
            shaded += usize::from(want & 15 < 15);
        }
        assert!(shaded > 10, "wrap {wrap_z}: {shaded} cells shaded by other stands");
    }
}

/// The glow volume equals [`Glow::build`] on small terrain with walls (a full wall, a cell
/// under half air that receives but passes nothing on, a floor at exactly half air), from
/// the host's emitters by both seams and an emitting stand on a candle curve: every byte
/// within one step.
#[test]
fn the_gpu_glow_equals_the_cpu_glow() {
    let Some(gpu) = open() else { return };
    let c = Config {
        width: 32,
        height: 16,
        depth: 32,
        ..Config::default()
    };
    let (w, h, d) = (c.width, c.height, c.depth);
    let solid = |x: u32, y: u32, z: u32| {
        y < 2
            || ((12..16).contains(&x) && y < 12)
            || ((20..24).contains(&x) && (4..8).contains(&y) && (8..12).contains(&z) && (x + y + z) % 8 < 5)
    };
    let material: Vec<Material> = (0..w * h * d)
        .map(|i| {
            let (x, y, z) = (i % w, i / (w * d), (i / w) % d);
            if solid(x, y, z) { Material::Rock } else { Material::Air }
        })
        .collect();
    let lib = tree();
    let mut feed = LifeFeed::new(&gpu, (w, h, d), true, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    let plant = stand(0, (24, 2, 1), &[], 2);
    feed.upsert(&[plant]);
    let mut encoder = gpu.encoder("glow keys");
    feed.record_expand(&gpu, &mut encoder, None).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(&gpu).unwrap();
    // Crown rows emit, trunk rows do not.
    let part: std::collections::HashMap<usize, u32> =
        out.bin_cells.iter().map(|e| (e[2] as usize, e[1] & 7)).collect();
    let mut rows: Vec<(u32, VoxelStyle)> = Vec::new();
    for (i, &k) in out.keys.iter().enumerate() {
        let emit = if part[&i] == 1 { [0.0; 4] } else { [0.5, 0.2, 0.05, 0.0] };
        rows.push((k, VoxelStyle { emit, ..VoxelStyle::default() }));
    }
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);
    feed.colour_rows(&rows);
    let marks = [([6u32, 9, 6], [0.05f32, 0.56, 0.94]), ([31, 9, 31], [0.9, 0.1, 0.7]), ([21, 6, 9], [0.3, 0.9, 0.2])];
    feed.mark_emitters(&marks);
    let (gain, reach) = (0.8, 3);
    feed.set_glow(GlowParams { gain, reach });
    feed.set_glow_terrain(&glow_terrain_counts((w, h, d), solid));
    let gains = [1.0, 0.7, 0.5];
    let mut encoder = gpu.encoder("glow test");
    feed.record_expand(&gpu, &mut encoder, None).unwrap();
    feed.record_glow(&gpu, &mut encoder, 5.0, &gains).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let got = feed.read_glow(&gpu).unwrap();
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "no validation errors");
    let mut emitters: Vec<((u32, u32, u32), [f32; 3])> = marks.iter().map(|&(p, rgb)| ((p[0], p[1], p[2]), rgb)).collect();
    for (i, cell) in out.cells.iter().enumerate() {
        if part[&i] != 1 {
            let (x, y, z) = (cell[0] & 4095, (cell[0] >> 12) & 1023, cell[0] >> 22);
            emitters.push(((x, y, z), [0.5, 0.2, 0.05].map(|k| k * gains[2])));
        }
    }
    let mut cpu = Glow::new(w, h, d).wrapping_z(true);
    cpu.set_terrain(&c, &material);
    cpu.build(emitters.into_iter(), gain, reach);
    assert_eq!(got.len(), cpu.bytes.len());
    let mut lit = 0;
    for (i, (a, b)) in got.iter().zip(&cpu.bytes).enumerate() {
        assert!((i32::from(*a) - i32::from(*b)).abs() <= 1, "glow cell {} channel {}: {a} against {b}", i / 4, i % 4);
        lit += usize::from(i % 4 < 3 && *b > 0);
    }
    assert!(lit > 50, "{lit} channels lit");
    // The wall's cells stay dark.
    assert_eq!(&cpu.at(3, 1, 1)[..], &[0, 0, 0]);
}
