//! Independent requirement oracle: sort hand-built claims in stamp order, call
//! Stands::place, and compare visible GPU cells and GPU-resolved sample colours.
#![forbid(unsafe_code)]

use super::super::*;
use cubarium_gpu::voxel::VoxelStyle;
use cubarium_gpu::wgpu_backend::{Gpu, life_feed::*, upload::UploadRing, world_feed::WorldFeed};
use cubarium_voxel::{Config, World};
use std::collections::BTreeMap;

const DIMS: (u32, u32, u32) = (16, 16, 16);

#[derive(Clone)]
struct Claim {
    site: (u32, u32, u32, u32),
    slot: u32,
    anchor: [u32; 3],
    cells: Vec<ShapeCell>,
}

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => {
            eprintln!(
                "rf_w5 independent: GPU executing on {:?}",
                gpu.adapter.get_info()
            );
            Some(gpu)
        }
        Err(e) => {
            eprintln!("SKIPPED rf_w5 independent: GPU unavailable: {e}");
            None
        }
    }
}

fn row(slot: u32) -> VoxelStyle {
    let t = (slot + 1) as f32 / 40.0;
    VoxelStyle::new([t, 0.11, 0.23], [0.17, t, 0.31], [0.37, 0.19, t])
}

fn part(tag: u8, style: u16) -> Part {
    match tag >> 4 {
        0 => Part::Trunk(style),
        3 => Part::Crown { style, heart: true },
        _ => Part::Crown {
            style,
            heart: false,
        },
    }
}

// Each species has a deliberately distinct row. Fill every key variant for it:
// the tested lookup runs through the GPU bindings, never LifeFeed::row_of.
fn paint(feed: &mut LifeFeed, n: u32) {
    feed.colour_rows(
        &(0..n)
            .flat_map(|s| (s * 120..(s + 1) * 120).map(move |k| (k, row(s))))
            .collect::<Vec<_>>(),
    );
}

fn check(gpu: &Gpu, claims: &[Claim]) {
    let world = World::empty(Config {
        width: 16,
        height: 16,
        depth: 16,
        ..Config::default()
    });
    let mut stamp = Stands::empty(16, 16, 16);
    stamp.track_owners();
    stamp.styles = (0..claims.len())
        .map(|s| {
            let r = row(s as u32);
            Style {
                wood: r.wood[..3].try_into().unwrap(),
                crown: r.crown[..3].try_into().unwrap(),
                heart: r.heart[..3].try_into().unwrap(),
            }
        })
        .collect();
    let mut ordered = claims.to_vec();
    ordered.sort_by_key(|c| c.site);
    for c in &ordered {
        stamp.placing = c.slot + 1;
        for sc in &c.cells {
            let x = i64::from(c.anchor[0]) + i64::from(sc.offset[0]);
            let y = (c.anchor[1] as i32 + sc.offset[1]) as u32;
            let z = (c.anchor[2] as i32 + sc.offset[2]).rem_euclid(16) as u32;
            stamp.place(&world.view(), Cell { x, y, z }, part(sc.tag, c.slot as u16));
        }
    }
    let mut lib = ShapeLib::new(KeyLayout {
        materials: 1,
        bands: 1,
        wilt_levels: 1,
        warm: 0,
        lip_material: 0,
    });
    let records: Vec<_> = claims
        .iter()
        .map(|c| {
            let shape = lib.push(&c.cells, 2, None).unwrap();
            GpuInstance {
                slot: c.slot,
                id: split_id(100 + u64::from(c.slot)),
                anchor: pack_anchor(c.anchor[0], c.anchor[1], c.anchor[2]),
                shape,
                prev_shape: shape,
                bits: BIT_ALIVE
                    | BIT_SETTLED
                    | c.slot << SPECIES_SHIFT
                    | pack_order(c.site.1, c.site.3),
                site: c.site.0 | c.site.2 << 16,
                fill: [FULL; 4],
                prev_fill: [FULL; 4],
                accent: FULL,
                prev_accent: FULL,
                ..Default::default()
            }
        })
        .collect();
    let mut feed = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
    paint(&mut feed, claims.len() as u32);
    feed.upsert(&records);
    let mut wf = WorldFeed::new(gpu, DIMS, true, &[]).unwrap();
    let volume = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rf_w5 independent volume"),
        size: wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 16,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba8Uint,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut enc = gpu.encoder("rf_w5 independent claims");
    let out = feed.record_expand(gpu, &mut enc, Some(wf.dirty())).unwrap();
    let draw = feed
        .record_draw(
            gpu,
            &mut enc,
            10.0,
            &LifeWind {
                breeze: Default::default(),
                seconds: 0.0,
                rain: [0.0; 3],
            },
            &[],
        )
        .unwrap();
    let mut ring = UploadRing::new(gpu, 4096, 1);
    let mut upload = ring.begin(gpu, 0).unwrap();
    wf.record_compose(
        gpu,
        &mut enc,
        &mut upload,
        &volume,
        &cubarium_gpu::wgpu_backend::world_feed::LifeBins {
            offsets: out.bins.offsets.clone(),
            cells: out.bins.cells.clone(),
            bricks: out.bins.bricks,
        },
        None,
        u32::MAX,
    )
    .unwrap();
    upload.finish(&mut enc);
    gpu.queue.submit([enc.finish()]);
    let read = feed.read(gpu).unwrap();
    let shown = probe_shown_cells(gpu, &draw, read.cells.len() as u32).unwrap();
    let voxels = wf.read_volume(gpu, &volume).unwrap();
    let mut winners = BTreeMap::new();
    let mut overlaps = BTreeMap::<u32, usize>::new();
    for (i, c) in read.cells.iter().enumerate() {
        *overlaps.entry(c[0]).or_default() += 1;
        let size = cubarium_gpu::plants::cell_scale(
            10.0,
            f32::from_bits(c[2]),
            c[1] & 0x80000 != 0,
            draw.grow_s,
        );
        if size == 0.0 {
            continue;
        }
        assert!((size - 1.0).abs() < 0.0001, "settled winner is whole");
        assert!(
            winners.insert(c[0], i).is_none(),
            "more than one shown cell at {}",
            c[0]
        );
    }
    assert!(overlaps.values().any(|&n| n > 1), "fixture must overlap");
    assert_eq!(
        winners.len(),
        stamp.stamped().count(),
        "no missing/extra occupied voxels"
    );
    for (&packed, &i) in &winners {
        let (x, y, z) = (packed & 4095, (packed >> 12) & 1023, packed >> 22);
        let slot = read.cells[i][1] & 0x7ffff;
        assert_eq!(
            Some(slot as usize),
            stamp.owner(i64::from(x), y, z),
            "owner at ({x},{y},{z})"
        );
        let p = stamp.at(i64::from(x), i64::from(y), z);
        let style = stamp.style(p).unwrap();
        let want = match p {
            Part::Trunk(_) => style.wood,
            Part::Crown { heart: true, .. } => style.heart,
            _ => style.crown,
        };
        assert_eq!(shown[i].cell, Some(i as u32), "sample names its own cell");
        for (a, b) in shown[i].colour.into_iter().zip(want) {
            assert!((a - b).abs() < 0.0001, "GPU colour {a} != stamp colour {b}");
        }
        let v = voxels[(x + 16 * (y + 16 * z)) as usize];
        let want_part = match p {
            Part::Trunk(_) => 1,
            Part::Crown { heart: true, .. } => 3,
            _ => 2,
        };
        assert_eq!(
            (v.0[0] >> 2) & 7,
            want_part,
            "compose and draw choose the same part at ({x},{y},{z})"
        );
    }
    assert!(gpu.take_errors().is_empty(), "GPU validation errors");
}

fn cell(tag: u8, offset: [i32; 3]) -> ShapeCell {
    ShapeCell {
        tag,
        offset,
        material: 0,
        rank: 0,
    }
}
fn pair(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32), tags: [u8; 2]) -> Vec<Claim> {
    vec![
        Claim {
            site: a,
            slot: 1,
            anchor: [8, 8, 8],
            cells: vec![cell(tags[0], [0; 3])],
        },
        Claim {
            site: b,
            slot: 0,
            anchor: [8, 8, 8],
            cells: vec![cell(tags[1], [0; 3])],
        },
    ]
}

// Keep GPU boundary checks in nextest's existing sink::gpu lane.
mod sink {
    mod gpu {
        use super::super::*;
        #[test]
        fn rf_w5_site_order_overrides_slot_in_each_coordinate() {
            let Some(gpu) = open() else { return };
            for (a, b) in [
                ((2, 14, 14, 3), (3, 1, 1, 0)),
                ((4, 2, 14, 3), (4, 3, 1, 0)),
                ((4, 4, 2, 3), (4, 4, 3, 0)),
                ((4, 4, 4, 0), (4, 4, 4, 3)),
            ] {
                // Crown and heart tie in rank, but compose can distinguish their parts.
                check(&gpu, &pair(a, b, [0x10, 0x30]));
                let mut reverse = pair(a, b, [0x30, 0x10]);
                for c in &mut reverse {
                    c.slot ^= 1;
                }
                check(&gpu, &reverse);
            }
        }

        #[test]
        fn rf_w5_trunk_beats_a_later_crown_in_draw_and_compose() {
            let Some(gpu) = open() else { return };
            for tags in [[0, 0x10], [0, 0x30]] {
                check(&gpu, &pair((1, 1, 1, 0), (14, 14, 14, 3), tags));
            }
        }

        #[test]
        fn rf_w5_seeded_overlaps_match_cpu_stamp_and_gpu_colour_tables() {
            let Some(gpu) = open() else { return };
            for seed in [0x1732_u32, 0x9876, 0x5eed, 0xbad5] {
                let mut state = seed;
                let mut next = || {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    state ^ (state >> 16)
                };
                let mut claims = Vec::new();
                for slot in 0..24 {
                    let site = (next() % 16, next() % 16, next() % 16, next() % 4);
                    let anchor = [next() % 3, 6 + next() % 2, next() % 3];
                    let cells = (0..3)
                        .map(|j| cell([0, 0x10, 0x30][(next() % 3) as usize], [j - 1, 0, 0]))
                        .collect();
                    claims.push(Claim {
                        site,
                        slot,
                        anchor,
                        cells,
                    });
                }
                // Ensure unique stamp positions and exercise y/z/layer independently of slots.
                for (i, c) in claims.iter_mut().enumerate() {
                    c.site.1 = i as u32 / 4;
                    c.site.3 = i as u32 % 4;
                }
                for i in (1..claims.len()).rev() {
                    let j = next() as usize % (i + 1);
                    let s = claims[i].slot;
                    claims[i].slot = claims[j].slot;
                    claims[j].slot = s;
                }
                check(&gpu, &claims);
            }
        }
    }
}

#[path = "stand_rf_og_independent_tests.rs"]
mod rf_og;
