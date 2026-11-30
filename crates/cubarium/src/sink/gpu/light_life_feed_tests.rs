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


// Independent RF-LIFE properties. References below start with authored inputs and the
// CPU rules; no expected cell set or light value is taken from a settled GPU expansion.
#[test]
fn rf_life_seeded_stamp_and_indirect_count() {
    use crate::voxel::{
        colours,
        model::{self, ModelCell, Tag, stamp_plant_turned},
        stand::Cell,
    };
    use cubarium_gpu::{
        plants::{Breeze, unpack_cell},
        wgpu_backend::life_feed::{BIT_SETTLED, LifeWind, fill_q24, read_words},
    };
    use cubarium_voxel::{Topology, World};
    use std::collections::{BTreeMap, BTreeSet};
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing seeded CPU-stamp reference");
    let mut seed = 0x17a9_9d63_1f04_a285u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    let mut authored = BTreeMap::new();
    for _ in 0..70 {
        let xyz = [
            (next() % 7) as i32 - 3,
            (next() % 10) as i32 - 1,
            (next() % 7) as i32 - 3,
        ];
        let layer = (next() % 4) as u8;
        let tag = match next() % 4 {
            0 => Tag::Trunk,
            1 => Tag::Drape(layer),
            _ => Tag::Foliage(layer),
        };
        authored.insert(
            xyz,
            ModelCell {
                offset: xyz,
                material: 1 + layer,
                tag,
            },
        );
    }
    let model: Vec<_> = authored.into_values().collect();
    let top = model.iter().map(|c| c.offset[1]).max().unwrap();
    let layout = KeyLayout {
        materials: model::PALETTE.len() as u32,
        bands: u32::from(colours::BANDS),
        wilt_levels: u32::from(model::WILT_LEVELS),
        warm: model::WARM,
        lip_material: model::named_index("p2"),
    };
    let mut lib = ShapeLib::new(layout);
    let shape = lib
        .push(
            &model
                .iter()
                .map(|c| ShapeCell {
                    offset: c.offset,
                    tag: c.tag.to_byte(),
                    material: c.material,
                    rank: 0,
                })
                .collect::<Vec<_>>(),
            top,
            None,
        )
        .unwrap();
    let dims = (20, 12, 20);
    for topology in [Topology::Torus, Topology::Ring] {
        let world = World::empty(Config {
            width: dims.0,
            height: dims.1,
            depth: dims.2,
            topology,
            ..Config::default()
        });
        let view = world.view();
        let mut feed = LifeFeed::new(&gpu, dims, topology == Topology::Torus, &lib).unwrap();
        let mut expected = BTreeMap::new();
        let mut records = Vec::new();
        for quarter in 0..4u8 {
            for fill_index in 0..5 {
                for at in [(0, 2, 0), (19, 3, 19), (1, 10, 19)] {
                    let slot = records.len() as u32;
                    let id = next() << 32 | next();
                    // Binary fractions avoid a CPU/GPU threshold quantisation ambiguity.
                    let fills = [
                        fill_index as f64 / 4.0,
                        (next() % 5) as f64 / 4.0,
                        (next() % 5) as f64 / 4.0,
                        (next() % 5) as f64 / 4.0,
                    ];
                    let fill = fills.map(fill_q24);
                    let reference: BTreeSet<_> = stamp_plant_turned(
                        &model,
                        Cell {
                            x: i64::from(at.0),
                            y: at.1,
                            z: at.2,
                        },
                        id,
                        quarter,
                        &fills,
                        &view,
                    )
                    .into_iter()
                    .map(|(c, m)| {
                        (
                            (c.x.rem_euclid(i64::from(dims.0)) as u32, c.y, c.z),
                            colours::band(m.offset[1], top),
                        )
                    })
                    .collect();
                    expected.insert(slot, reference);
                    records.push(GpuInstance {
                        slot,
                        id: split_id(id),
                        anchor: pack_anchor(at.0, at.1, at.2),
                        shape,
                        prev_shape: shape,
                        fill,
                        prev_fill: fill,
                        bits: BIT_ALIVE | BIT_SETTLED | u32::from(quarter),
                        ..GpuInstance::default()
                    });
                }
            }
        }
        feed.upsert(&records);
        for removed in [false, true] {
            if removed {
                feed.remove(&[0, 7, 21]);
                for s in [0, 7, 21] {
                    expected.insert(s, BTreeSet::new());
                }
            }
            let mut encoder = gpu.encoder("independent seeded expansion");
            feed.record_expand(&gpu, &mut encoder, None).unwrap();
            let draw = feed
                .record_draw(
                    &gpu,
                    &mut encoder,
                    50.0,
                    &LifeWind {
                        breeze: Breeze {
                            period_s: 0.0,
                            ..Default::default()
                        },
                        seconds: 0.0,
                        rain: [0.0; 3],
                    },
                    &[1.0],
                )
                .unwrap();
            gpu.queue.submit([encoder.finish()]);
            let got = feed.read(&gpu).unwrap();
            let mut actual: BTreeMap<u32, BTreeSet<_>> =
                expected.keys().map(|&s| (s, BTreeSet::new())).collect();
            // RF-W5-PLANTS: every record is settled, so in each voxel exactly one cell stays
            // and every other (a lost claim) is leaving.
            let mut kept: BTreeMap<[u32; 3], usize> = BTreeMap::new();
            for (i, &cell) in got.cells.iter().enumerate() {
                let (xyz, slot, _, leaving, _) = unpack_cell(cell);
                *kept.entry(xyz).or_default() += usize::from(!leaving);
                let band = ((got.keys[i] / (2 * 3 * 4 * layout.wilt_levels)) % layout.bands) as u8;
                assert!(
                    actual
                        .get_mut(&slot)
                        .unwrap()
                        .insert(((xyz[0], xyz[1], xyz[2]), band)),
                    "duplicate cell"
                );
            }
            assert!(kept.values().all(|&n| n == 1), "one claim a voxel");
            for (slot, want) in &expected {
                let got = &actual[slot];
                assert!(
                    got == want,
                    "CPU stamp slot {slot}, {topology:?}, removed={removed}: extra {:?}; missing {:?}",
                    got.difference(want).take(5).collect::<Vec<_>>(),
                    want.difference(got).take(5).collect::<Vec<_>>()
                );
            }
            let total: usize = expected.values().map(BTreeSet::len).sum();
            assert!(total > 0);
            assert_eq!(
                read_words(&gpu, &draw.args, 16).unwrap(),
                [36, total as u32, 0, 0]
            );
            let mut seen = BTreeSet::new();
            for (brick, limits) in got.bin_offsets.windows(2).enumerate() {
                for entry in &got.bin_cells[limits[0] as usize..limits[1] as usize] {
                    assert!(seen.insert(entry[2]));
                    let (xyz, slot, ..) = unpack_cell(got.cells[entry[2] as usize]);
                    assert_eq!(entry[0] >> 12, slot);
                    assert_eq!(
                        brick as u32,
                        xyz[0] / 8
                            + dims.0.div_ceil(8) * (xyz[1] / 8 + dims.1.div_ceil(8) * (xyz[2] / 8))
                    );
                }
            }
            assert_eq!(seen.len(), total);
        }
    }
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_life_canopy_seams_merge_and_leaving_shade() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing CPU canopy reference");
    let (w, h, d) = (24, 16, 24);
    let lib = tree();
    // Five distinct heights at one column force the CPU's four-step merge; another
    // disc at the same height multiplies transmission. Both axes cross their seams.
    let inputs = [
        (0, 0, 3, 384),
        (0, 0, 5, 768),
        (0, 0, 7, 640),
        (0, 0, 9, 512),
        (0, 0, 11, 896),
        (0, 0, 7, 512),
        (23, 23, 6, 256),
    ];
    for wrap_z in [false, true] {
        let mut f = LifeFeed::new(&gpu, (w, h, d), wrap_z, &lib).unwrap();
        f.set_timing(LifeTiming {
            fade_s: 2.5,
            grow_s: 0.5,
            jitter: 0.0,
            colour_fade_s: 4.0,
        });
        let records: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(s, &(x, z, y, t))| stand(s as u32, (x, 1, z), &[(y, t, 3, 9)], 0))
            .collect();
        f.upsert(&records);
        for share in [-1.0f32, 0.0, 0.19, 0.53, 0.87, 1.0] {
            if share == 0.0 {
                f.leave(&(0..records.len() as u32).collect::<Vec<_>>(), 20.0);
            }
            let mut enc = gpu.encoder("independent canopy reference");
            f.record_expand(&gpu, &mut enc, None).unwrap();
            f.record_canopy(&gpu, &mut enc, 20.0 + share * 2.5, None)
                .unwrap();
            gpu.queue.submit([enc.finish()]);
            let got = f.read_canopy(&gpu).unwrap();
            let q = share.clamp(0.0, 1.0);
            let left = 1.0 - q * q * (3.0 - 2.0 * q);
            let mut cpu = Canopy::new(w, d).wrapping_z(wrap_z);
            if share < 1.0 {
                for &(x, z, y, t) in &inputs {
                    let disc = Disc {
                        x: i64::from(x),
                        z: i64::from(z),
                        cell: i64::from(y),
                        reach: 3,
                        r2: 9.0,
                        t: 1.0 - (1.0 - f32::from(t) / 1024.0) * left,
                    };
                    Canopy::each_column(w, d, wrap_z, &disc, |col| cpu.add(col, y, disc.t));
                }
            }
            let mut expected = vec![0; (w * d) as usize * CANOPY_STEPS * 4];
            cpu.write(&mut expected);
            for (a, b) in got.chunks_exact(4).zip(expected.chunks_exact(4)) {
                assert_eq!(
                    &a[..2],
                    &b[..2],
                    "canopy height, share={share}, wrap={wrap_z}"
                );
                assert!(
                    a[2].abs_diff(b[2]) <= 1,
                    "transmission share={share}: {} vs {}",
                    a[2],
                    b[2]
                );
                assert_eq!(a[3], b[3]);
            }
        }
    }
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_life_glow_seams_barriers_and_zero_reach() {
    let Some(gpu) = open() else { return };
    println!("rf_life: GPU executing CPU glow reference");
    let (w, h, d) = (24, 16, 24);
    let lib = tree();
    // Source pairs share one glow cell. The wall has one entirely solid cell and
    // another with less than half air, so reception and propagation differ.
    let solid = |x: u32, y: u32, z: u32| x == 12 || ((12..16).contains(&x) && z < 4 && y < 7);
    let material: Vec<_> = (0..w * h * d)
        .map(|i| {
            if solid(i % w, i / (w * d), (i / w) % d) {
                Material::Rock
            } else {
                Material::Air
            }
        })
        .collect();
    let sources = [
        ([0, 5, 0], [0.12, 0.03, 0.04]),
        ([1, 6, 1], [0.05, 0.13, 0.02]),
        ([23, 9, 23], [0.02, 0.07, 0.19]),
        ([10, 5, 1], [0.09, 0.03, 0.12]),
    ];
    for wrap_z in [false, true] {
        let c = Config {
            width: w,
            height: h,
            depth: d,
            ..Config::default()
        };
        let mut f = LifeFeed::new(&gpu, (w, h, d), wrap_z, &lib).unwrap();
        f.set_glow_terrain(&glow_terrain_counts((w, h, d), solid));
        f.mark_emitters(&sources);
        let mut cpu = Glow::new(w, h, d).wrapping_z(wrap_z);
        cpu.set_terrain(&c, &material);
        for reach in [0, 2] {
            f.set_glow(GlowParams { gain: 0.7, reach });
            let mut enc = gpu.encoder("independent glow reference");
            f.record_expand(&gpu, &mut enc, None).unwrap();
            f.record_glow(&gpu, &mut enc, 123.0, &[1.0]).unwrap();
            gpu.queue.submit([enc.finish()]);
            let got = f.read_glow(&gpu).unwrap();
            cpu.build(
                sources.iter().map(|&(p, rgb)| ((p[0], p[1], p[2]), rgb)),
                0.7,
                reach,
            );
            assert_eq!(got.len(), cpu.bytes.len());
            assert!(cpu.bytes.chunks_exact(4).any(|v| v[..3] != [0; 3]));
            for (i, (&a, &b)) in got.iter().zip(&cpu.bytes).enumerate() {
                assert!(
                    a.abs_diff(b) <= 1,
                    "glow byte {i}: {a} vs {b}, reach={reach}, wrap={wrap_z}"
                );
            }
        }
    }
    assert!(gpu.take_errors().is_empty());
}
