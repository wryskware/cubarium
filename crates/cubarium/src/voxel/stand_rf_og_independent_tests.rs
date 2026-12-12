//! Independent RF-OUTLINE / RF-GLOW oracles over hand-built CPU stamps.
#![forbid(unsafe_code)]
use super::*;
use cubarium_voxel::{CellEdit, Material};

const RGB: [[f32; 3]; 3] = [[0.5, 0.125, 0.25], [0.0625, 0.75, 0.375], [0.0; 3]];
const START: f32 = 10.0;

#[derive(Clone)]
struct Stand {
    slot: u32,
    style: usize,
    at: [u32; 3],
    site: (u32, u32, u32, u32),
    cells: Vec<ShapeCell>,
}

fn single(slot: u32, style: usize, at: [u32; 3]) -> Stand {
    Stand {
        slot,
        style,
        at,
        site: (slot + 1, 1, 1, 0),
        cells: vec![cell(0x10, [0; 3])],
    }
}

struct Frame {
    cells: LifeRead,
    table: Vec<[u32; 4]>,
    sources: Vec<[f32; 3]>,
    volume: Vec<cubarium_gpu::voxel::VoxelTexel>,
}

struct Tiny {
    dims: (u32, u32, u32),
    world: World,
    stands: Vec<Stand>,
    feed: LifeFeed,
    wf: WorldFeed,
    lane: wgpu::Buffer,
    volume: wgpu::Texture,
}

impl Tiny {
    fn new(gpu: &Gpu, dims: (u32, u32, u32), stands: Vec<Stand>, rocks: &[[u32; 3]]) -> Self {
        let (w, h, d) = dims;
        let mut world = World::empty(Config {
            width: w,
            height: h,
            depth: d,
            ..Config::default()
        });
        world.apply_batch(
            &rocks
                .iter()
                .map(|p| CellEdit {
                    x: p[0].into(),
                    y: p[1],
                    z: p[2],
                    material: Material::Rock,
                })
                .collect::<Vec<_>>(),
        );
        let mut lib = ShapeLib::new(KeyLayout {
            materials: 1,
            bands: 1,
            wilt_levels: 1,
            warm: 0,
            lip_material: 0,
        });
        let records: Vec<_> = stands
            .iter()
            .map(|s| {
                let shape = lib.push(&s.cells, 0, None).unwrap();
                GpuInstance {
                    slot: s.slot,
                    id: split_id(1000 + u64::from(s.slot)),
                    anchor: pack_anchor(s.at[0], s.at[1], s.at[2]),
                    shape,
                    prev_shape: shape,
                    bits: BIT_ALIVE
                        | BIT_SETTLED
                        | (s.style as u32) << SPECIES_SHIFT
                        | pack_order(s.site.1, s.site.3),
                    site: s.site.0 | s.site.2 << 16,
                    fill: [FULL; 4],
                    prev_fill: [FULL; 4],
                    accent: FULL,
                    prev_accent: FULL,
                    t0: START,
                    ..Default::default()
                }
            })
            .collect();
        let mut feed = LifeFeed::new(gpu, dims, true, &lib).unwrap();
        feed.set_timing(LifeTiming {
            fade_s: 1.0,
            grow_s: 1.0,
            jitter: 0.0,
            colour_fade_s: 0.0,
        });
        feed.set_glow(GlowParams {
            gain: 1.0,
            reach: 0,
        });
        feed.upsert(&records);
        let mut enc = gpu.encoder("rf_og fixture keys");
        feed.record_expand(gpu, &mut enc, None).unwrap();
        gpu.queue.submit([enc.finish()]);
        // Use the key readback only to install fixture colours. Expectations below come
        // from the authored stands and Stands::place, never these expanded cells.
        let read = feed.read(gpu).unwrap();
        let mut rows = BTreeMap::new();
        for (c, &key) in read.cells.iter().zip(&read.keys) {
            let s = stands.iter().find(|s| s.slot == c[1] & 0x7ffff).unwrap();
            let mut row = VoxelStyle::new([0.2; 3], [0.3; 3], [0.4; 3]);
            row.emit = [RGB[s.style][0], RGB[s.style][1], RGB[s.style][2], 0.0];
            if let Some(old) = rows.insert(key, row) {
                assert_eq!(
                    old, row,
                    "different fixture styles must have different keys"
                );
            }
        }
        feed.colour_rows(&rows.into_iter().collect::<Vec<_>>());
        let lane = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rf_og terrain lane"),
            size: u64::from(w * h * d).next_multiple_of(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let volume = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rf_og composed volume"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: d,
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
        let wf = WorldFeed::new(gpu, dims, true, &[]).unwrap();
        let tiny = Self {
            dims,
            world,
            stands,
            feed,
            wf,
            lane,
            volume,
        };
        tiny.upload_terrain(gpu);
        tiny
    }

    fn upload_terrain(&self, gpu: &Gpu) {
        let (w, h, d) = self.dims;
        let mut codes: Vec<u8> = (0..w * h * d)
            .map(|i| {
                self.world
                    .view()
                    .material_at((i % w).into(), (i / w) % h, i / (w * h)) as u8
            })
            .collect();
        codes.resize(codes.len().next_multiple_of(4), 0);
        gpu.queue.write_buffer(&self.lane, 0, &codes);
    }

    fn stamp(&self) -> Stands {
        let (w, h, d) = self.dims;
        let mut stamp = Stands::empty(w, h, d);
        stamp.track_owners();
        // A style is shared by species and part class, just as model styles are;
        // a different stand is deliberately not a new style.
        stamp.emits = (0..12).map(|i| Some((RGB[i / 4], true))).collect();
        let mut order = self.stands.clone();
        order.sort_by_key(|s| s.site);
        for s in &order {
            stamp.placing = s.slot + 1;
            for c in &s.cells {
                let [dx, dy, dz] = c.offset;
                let p = Cell {
                    x: i64::from(s.at[0]) + i64::from(dx),
                    y: (s.at[1] as i32 + dy) as u32,
                    z: (s.at[2] as i32 + dz).rem_euclid(d as i32) as u32,
                };
                let style = (4 * s.style + usize::from(c.tag >> 4)) as u16;
                stamp.place(&self.world.view(), p, part(c.tag, style));
            }
        }
        stamp
    }

    fn frame(&mut self, gpu: &Gpu, now: f32) -> Frame {
        let mut enc = gpu.encoder("rf_og real life passes");
        let out = self
            .feed
            .record_expand(gpu, &mut enc, Some(self.wf.dirty()))
            .unwrap();
        let mut solid = [0; 8];
        let rock = Material::Rock as usize;
        solid[rock / 32] |= 1 << (rock % 32);
        self.feed
            .record_glow_terrain(gpu, &mut enc, &self.lane, solid)
            .unwrap();
        self.feed.record_plant_bytes(gpu, &mut enc).unwrap();
        let emit = self.feed.record_emit_table(gpu, &mut enc, now).unwrap();
        self.feed
            .record_glow(gpu, &mut enc, now, &[1.0; 20])
            .unwrap();
        // These cells are the buffer the real plant draw binds.
        self.feed
            .record_draw(
                gpu,
                &mut enc,
                now,
                &LifeWind {
                    breeze: Default::default(),
                    seconds: 0.0,
                    rain: [0.0; 3],
                },
                &[1.0; 20],
            )
            .unwrap();
        let mut ring = UploadRing::new(gpu, 4096, 1);
        let mut upload = ring.begin(gpu, 0).unwrap();
        self.wf.dirty_all(&mut enc, &mut upload).unwrap();
        self.wf
            .record_compose(
                gpu,
                &mut enc,
                &mut upload,
                &self.volume,
                &cubarium_gpu::wgpu_backend::world_feed::LifeBins {
                    offsets: out.bins.offsets,
                    cells: out.bins.cells,
                    bricks: out.bins.bricks,
                },
                None,
                u32::MAX,
            )
            .unwrap();
        upload.finish(&mut enc);
        gpu.queue.submit([enc.finish()]);
        let result = Frame {
            cells: self.feed.read(gpu).unwrap(),
            table: self.feed.read_emit_table(gpu, emit.cap).unwrap(),
            sources: self.feed.read_glow_sources(gpu).unwrap(),
            volume: self.wf.read_volume(gpu, &self.volume).unwrap(),
        };
        assert!(gpu.take_errors().is_empty(), "GPU validation errors");
        result
    }

    fn assert_edges(&self, frame: &Frame) -> usize {
        let stamp = self.stamp();
        let (w, h, _) = self.dims;
        let mut shown = BTreeMap::new();
        let mut crowns = 0;
        for c in &frame.cells.cells {
            let (p, slot, _, leaving, _) = cubarium_gpu::plants::unpack_cell(*c);
            if leaving
                || self
                    .world
                    .view()
                    .material_at(p[0].into(), p[1], p[2])
                    .is_solid()
            {
                continue;
            }
            assert!(shown.insert(p, slot).is_none(), "one shown cell per voxel");
            assert_eq!(stamp.owner(p[0].into(), p[1], p[2]), Some(slot as usize));
            let part = stamp.at(p[0].into(), p[1].into(), p[2]);
            if !matches!(part, Part::Crown { .. }) {
                continue;
            }
            crowns += 1;
            let bits = u32::from(!stamp.crown_continues(part, i64::from(p[0]) - 1, p[1], p[2]))
                | u32::from(!stamp.crown_continues(part, i64::from(p[0]) + 1, p[1], p[2])) << 1;
            assert_eq!((c[3] >> 27) & 3, bits, "plant edges at {p:?}");
            let v = frame.volume[(p[0] + w * (p[1] + h * p[2])) as usize];
            assert_eq!(u32::from(v.0[0] >> 5) & 3, bits, "volume edges at {p:?}");
        }
        assert_eq!(
            shown.len(),
            stamp.stamped().count(),
            "GPU and CPU occupy the same voxels"
        );
        crowns
    }

    fn expected_sources(&self) -> Vec<[f32; 3]> {
        let stamp = self.stamp();
        let (w, h, d) = self.dims;
        let (gw, gh, gd) = (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4));
        let mut expected = vec![[0.0; 3]; (gw * gh * gd) as usize];
        for (x, y, z) in stamp.cells() {
            let rgb = stamp.emission(stamp.at(x.into(), y.into(), z)).unwrap();
            let i = (x / 4 + gw * (y / 4 + gh * (z / 4))) as usize;
            for k in 0..3 {
                expected[i][k] += rgb[k];
            }
        }
        expected
    }
}

fn sources_equal(got: &[[f32; 3]], want: &[[f32; 3]]) {
    assert_eq!(got.len(), want.len());
    for (i, (a, b)) in got.iter().zip(want).enumerate() {
        for k in 0..3 {
            assert!(
                (a[k] - b[k]).abs() < 0.001,
                "glow cell {i} channel {k}: {} != {}",
                a[k],
                b[k]
            );
        }
    }
}

// Decode the renderer's crownEdge input, including the glyph bit itself. This reads
// GPU data; no CPU copy of crown_edges or emit_edges supplies the expected share.
fn edge(frame: &Frame, dims: (u32, u32, u32), p: [u32; 3], side: u32) -> f32 {
    let c = frame
        .cells
        .cells
        .iter()
        .find(|c| {
            let (at, slot, _, leaving, _) = cubarium_gpu::plants::unpack_cell(**c);
            at == p && slot == 0 && !leaving
        })
        .expect("settled reference crown");
    if (c[3] >> (27 + side)) & 1 == 0 {
        return 0.0;
    }
    let key = p[0] + dims.0 * (p[1] + dims.1 * p[2]) + 1;
    let Some(entry) = frame.table.iter().find(|e| e[0] == key) else {
        return 1.0;
    };
    assert_eq!((entry[3] >> 16) & 255, 0, "plant edge, no vine override");
    let code = (entry[3] >> (side * 8)) & 255;
    if code == 0 {
        1.0
    } else {
        (code - 1) as f32 / 254.0
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn corpus(dims: (u32, u32, u32), seed: u32) -> (Vec<Stand>, Vec<[u32; 3]>) {
    let (w, _, _) = dims;
    // Guaranteed same-style borders at a brick boundary and the x seam, a different
    // style, a trunk, an empty neighbour, and a terrain-buried same-style neighbour.
    let mut stands = vec![
        single(0, 0, [7, 5, 2]),
        single(1, 0, [8, 5, 2]),
        single(2, 0, [w - 1, 5, 3]),
        single(3, 0, [0, 5, 3]),
        single(4, 0, [4, 5, 4]),
        single(5, 1, [5, 5, 4]),
        single(6, 0, [10, 5, 4]),
        single(7, 0, [11, 5, 4]),
        single(8, 0, [13, 5, 4]),
        single(9, 0, [14, 5, 4]),
        single(10, 0, [8, 5, 2]),
    ];
    stands[7].cells[0].tag = 0;
    let mut state = seed;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for slot in 11..35 {
        let style = (next() % 3) as usize;
        let at = [next() % w, 7 + next() % 2, 7 + next() % 3];
        let mut s = single(slot, style, at);
        s.site = (next() % w, slot / 4, next() % 12, slot % 4);
        s.cells = (-1..=1)
            .map(|dx| cell([0, 0x10, 0x30][(next() % 3) as usize], [dx, 0, 0]))
            .collect();
        stands.push(s);
    }
    // Shuffle the slot assignment independently of placement order.
    for i in (1..stands.len()).rev() {
        let j = next() as usize % (i + 1);
        let slot = stands[i].slot;
        stands[i].slot = stands[j].slot;
        stands[j].slot = slot;
    }
    (stands, vec![[14, 5, 4], [0, 7, 8], [w - 1, 8, 9]])
}

// Match nextest's existing serial GPU lane.
mod sink {
    pub(super) mod gpu {
        use super::super::*;

        #[test]
        fn rf_og_seeded_edges_match_cpu_stamp_and_composed_volume() {
            let Some(gpu) = open() else { return };
            let mut checked = 0;
            for (w, seed) in [(16, 0x7a31), (19, 0xe951)] {
                let dims = (w, 12, 13);
                let (stands, rocks) = corpus(dims, seed);
                let mut tiny = Tiny::new(&gpu, dims, stands, &rocks);
                let frame = tiny.frame(&gpu, START - 1.0);
                checked += tiny.assert_edges(&frame);
            }
            assert!(checked >= 20, "corpus exercises crowns, not just trunks");
        }

        #[test]
        fn rf_og_arriving_neighbour_fades_the_edge_across_x_wrap() {
            let Some(gpu) = open() else { return };
            let dims = (19, 8, 8);
            let p = [18, 4, 4];
            let mut tiny = Tiny::new(
                &gpu,
                dims,
                vec![single(0, 0, p), single(1, 0, [0, 4, 4])],
                &[],
            );
            tiny.feed.remove(&[1]);
            let before = tiny.frame(&gpu, START - 0.001);
            assert_eq!(edge(&before, dims, p, 1), 1.0);
            let mut arrival = tiny.feed.record(0);
            arrival.slot = 1;
            arrival.id = split_id(1001);
            arrival.anchor = pack_anchor(0, 4, 4);
            arrival.site = 2 | 1 << 16;
            arrival.bits &= !BIT_SETTLED;
            arrival.prev_fill = [0; 4];
            arrival.t0 = START;
            tiny.feed.upsert(&[arrival]);
            for dt in [0.0, 0.001, 0.2, 0.5, 0.8, 0.999, 1.0] {
                let frame = tiny.frame(&gpu, START + dt);
                let got = edge(&frame, dims, p, 1);
                assert!(
                    (got - (1.0 - smooth(dt))).abs() <= 1.0 / 254.0 + 0.0001,
                    "arrival {dt}: edge {got}"
                );
            }
            tiny.feed.expire(START + 1.01);
            assert_eq!(edge(&tiny.frame(&gpu, START + 1.01), dims, p, 1), 0.0);
        }

        #[test]
        fn rf_og_leaving_neighbour_fades_the_edge_across_bricks() {
            let Some(gpu) = open() else { return };
            let dims = (16, 8, 8);
            let p = [8, 4, 4];
            let mut tiny = Tiny::new(
                &gpu,
                dims,
                vec![single(0, 0, p), single(1, 0, [7, 4, 4])],
                &[],
            );
            assert_eq!(edge(&tiny.frame(&gpu, START - 0.001), dims, p, 0), 0.0);
            tiny.feed.leave(&[1], START);
            for dt in [0.0, 0.001, 0.2, 0.5, 0.8, 0.999, 1.0] {
                let frame = tiny.frame(&gpu, START + dt);
                let got = edge(&frame, dims, p, 0);
                assert!(
                    (got - smooth(dt)).abs() <= 1.0 / 254.0 + 0.0001,
                    "departure {dt}: edge {got}"
                );
            }
            tiny.feed.expire(START + 1.01);
            assert_eq!(edge(&tiny.frame(&gpu, START + 1.01), dims, p, 0), 1.0);
        }

        #[test]
        fn rf_og_replacement_of_same_style_never_flashes_an_edge() {
            let Some(gpu) = open() else { return };
            let dims = (16, 8, 8);
            let p = [7, 4, 4];
            let mut tiny = Tiny::new(
                &gpu,
                dims,
                vec![
                    single(0, 0, p),
                    single(1, 0, [8, 4, 4]),
                    single(2, 0, [8, 4, 4]),
                ],
                &[],
            );
            tiny.feed.remove(&[2]);
            assert_eq!(edge(&tiny.frame(&gpu, START - 0.001), dims, p, 1), 0.0);
            let mut arrival = tiny.feed.record(1);
            arrival.slot = 2;
            arrival.id = split_id(1002);
            arrival.site = 3 | 1 << 16;
            arrival.bits &= !BIT_SETTLED;
            arrival.prev_fill = [0; 4];
            arrival.t0 = START;
            tiny.feed.upsert(&[arrival]);
            for dt in [0.0, 0.001, 0.2, 0.5, 0.8, 0.999, 1.0] {
                assert_eq!(
                    edge(&tiny.frame(&gpu, START + dt), dims, p, 1),
                    0.0,
                    "replacement {dt}"
                );
            }
            tiny.feed.expire(START + 1.01);
            assert_eq!(edge(&tiny.frame(&gpu, START + 1.01), dims, p, 1), 0.0);
        }

        #[test]
        fn rf_og_seeded_glow_counts_cpu_emitting_voxels_once() {
            let Some(gpu) = open() else { return };
            for (w, seed) in [(16, 0x7a31), (19, 0xe951)] {
                let dims = (w, 12, 13);
                let (stands, rocks) = corpus(dims, seed);
                let mut tiny = Tiny::new(&gpu, dims, stands, &rocks);
                let expected = tiny.expected_sources();
                assert!(expected.iter().any(|e| e[0] > 0.0));
                sources_equal(&tiny.frame(&gpu, START - 1.0).sources, &expected);
            }
        }

        #[test]
        fn rf_og_settled_dark_winner_suppresses_emitting_losers() {
            let Some(gpu) = open() else { return };
            let p = [4, 4, 4];
            let mut tiny = Tiny::new(
                &gpu,
                (8, 8, 8),
                vec![single(0, 0, p), single(1, 1, p), single(2, 2, p)],
                &[],
            );
            let frame = tiny.frame(&gpu, START - 1.0);
            sources_equal(&frame.sources, &tiny.expected_sources());
            assert!(
                frame.sources.iter().all(|e| *e == [0.0; 3]),
                "a dark owner adds no losing colour"
            );
        }

        #[test]
        fn rf_og_glow_crossfades_loser_over_winner_grow_in() {
            let Some(gpu) = open() else { return };
            let p = [4, 4, 4];
            let dims = (8, 8, 8);
            let mut tiny = Tiny::new(&gpu, dims, vec![single(0, 0, p), single(1, 1, p)], &[]);
            let mut arrival = tiny.feed.record(1);
            tiny.feed.remove(&[1]);
            let before = tiny.frame(&gpu, START - 0.001);
            let source = 7; // (4,4,4) in this fixture's 2x2x2 glow grid.
            assert_eq!(before.sources[source], RGB[0]);
            arrival.bits &= !BIT_SETTLED;
            arrival.prev_fill = [0; 4];
            arrival.t0 = START;
            tiny.feed.upsert(&[arrival]);
            let mut samples = Vec::new();
            for dt in [0.0, 0.001, 0.2, 0.5, 0.8, 0.999, 1.0] {
                let frame = tiny.frame(&gpu, START + dt);
                eprintln!("glow grow-in {dt}: {:?}", frame.sources[source]);
                samples.push((dt, frame.sources));
            }
            tiny.feed.expire(START + 1.01);
            let settled = tiny.frame(&gpu, START + 1.01);
            eprintln!("glow after settling: {:?}", settled.sources[source]);
            for (dt, got) in samples {
                let share = smooth(dt);
                let mut want = vec![[0.0; 3]; 8];
                want[source] =
                    std::array::from_fn(|k| RGB[0][k] * (1.0 - share) + RGB[1][k] * share);
                sources_equal(&got, &want);
            }
            let mut want = vec![[0.0; 3]; 8];
            want[source] = RGB[1];
            sources_equal(&settled.sources, &want);
        }

        #[test]
        fn rf_og_bury_and_uncover_emitter_updates_on_next_record() {
            let Some(gpu) = open() else { return };
            let p = [4, 4, 4];
            let mut tiny = Tiny::new(
                &gpu,
                (8, 8, 8),
                vec![single(0, 0, p), single(1, 1, [1, 1, 1])],
                &[],
            );
            let first = tiny.frame(&gpu, START);
            sources_equal(&first.sources, &tiny.expected_sources());
            for material in [Material::Rock, Material::Air] {
                tiny.world.apply_batch(&[CellEdit {
                    x: 4,
                    y: 4,
                    z: 4,
                    material,
                }]);
                tiny.upload_terrain(&gpu);
                // No instance upsert, expire or clock advance can hide a stale lane.
                let frame = tiny.frame(&gpu, START);
                sources_equal(&frame.sources, &tiny.expected_sources());
                assert_eq!(frame.sources[0], RGB[1], "unrelated emitter is unchanged");
                assert_eq!(
                    frame.sources[7],
                    if material == Material::Rock {
                        [0.0; 3]
                    } else {
                        RGB[0]
                    }
                );
            }
        }
    }
}
