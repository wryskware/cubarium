//! RF-LIFE checkpoint 1: the GPU expansion of plant instances (`cubarium_gpu::wgpu_backend::
//! life_feed`) puts every instance's cells exactly where `model::stamp_plant_turned` puts
//! them, for every quarter turn, foliage fill and height band, across the x seam and the z
//! seam of a torus and against a ring's z walls; its bins hold every cell once in its own
//! brick; the bricks it marks dirty cover every cell; a removal and a fill change land on
//! the next expansion. The thinning hash is the CPU's own (ported in u32 pairs), so cells are
//! compared exactly. The worlds are air, since the GPU keeps cells inside solid terrain where
//! the CPU drops them. Needs a Vulkan device and skips with a printed reason when there is none.

use std::collections::{BTreeMap, BTreeSet};

use cubarium::voxel::colours;
use cubarium::voxel::model::{self, ModelCell, Tag, stamp_plant_turned};
use cubarium::voxel::stand::Cell;
use cubarium_gpu::plants::unpack_cell;
use cubarium_gpu::wgpu_backend::Gpu;
use cubarium_gpu::wgpu_backend::life_feed::{
    BIT_ALIVE, GpuInstance, KeyLayout, LifeFeed, LifeRead, SPECIES_SHIFT, ShapeCell, ShapeLib,
    fill_q24, pack_anchor, pack_look, split_id,
};
use cubarium_voxel::{Config, Topology, World};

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
        materials: model::PALETTE.len() as u32,
        bands: u32::from(colours::BANDS),
        wilt_levels: u32::from(model::WILT_LEVELS),
        warm: model::WARM,
        lip_material: model::named_index("p2"),
    }
}

/// A key's band: `ModelKey::index` is `(((((species·5 + class)·M + material)·B + band)·W +
/// wilt)·4 + heart·2 + ripe)·3 + lip)·2 + cured`.
fn band_of(key: u32) -> u8 {
    let k = keys();
    ((key / (2 * 3 * 4 * k.wilt_levels)) % k.bands) as u8
}

fn air(w: u32, h: u32, d: u32, topology: Topology) -> World {
    World::empty(Config {
        width: w,
        height: h,
        depth: d,
        topology,
        ..Config::default()
    })
}

fn mc(offset: [i32; 3], material: u8, tag: Tag) -> ModelCell {
    ModelCell {
        offset,
        material,
        tag,
    }
}

/// A small tree, asymmetric so every turn is told apart: a trunk, a 5×5 layer-0 crown, a
/// 3×3 layer-1 crown, a layer-1 drape, a warm and a plain accent, and two fallen cells.
fn tree() -> Vec<ModelCell> {
    let mut m = Vec::new();
    for dy in 0..5 {
        m.push(mc([0, dy, 0], 1, Tag::Trunk));
    }
    for dx in -2..=2 {
        for dz in -2..=2 {
            m.push(mc([dx, 5, dz], 2, Tag::Foliage(0)));
        }
    }
    for dx in -1..=1 {
        for dz in -1..=1 {
            m.push(mc([dx, 6, dz], 3, Tag::Foliage(1)));
        }
    }
    m.push(mc([2, 4, 1], 4, Tag::Drape(1)));
    m.push(mc([2, 3, 1], 4, Tag::Drape(1)));
    m.push(mc([0, 7, 0], model::WARM, Tag::Accent));
    m.push(mc([0, 7, 1], 5, Tag::Accent));
    m.push(mc([3, 0, 0], 2, Tag::Fallen(0)));
    m.push(mc([-3, 0, 1], 2, Tag::Fallen(0)));
    m
}

fn shape(cells: &[ModelCell]) -> Vec<ShapeCell> {
    cells
        .iter()
        .map(|c| ShapeCell {
            offset: c.offset,
            tag: c.tag.to_byte(),
            material: c.material,
            rank: 0,
        })
        .collect()
}

/// One instance to draw: its slot, stand id, anchor, quarter and layer fills.
#[derive(Clone)]
struct Case {
    slot: u32,
    id: u64,
    anchor: (u32, u32, u32),
    quarter: u8,
    fills: Vec<f64>,
}

fn record(c: &Case, shape: u32) -> GpuInstance {
    let mut fill = [fill_q24(1.0); 4];
    for (i, f) in c.fills.iter().enumerate() {
        fill[i] = fill_q24(*f);
    }
    GpuInstance {
        slot: c.slot,
        id: split_id(c.id),
        anchor: pack_anchor(c.anchor.0, c.anchor.1, c.anchor.2),
        shape,
        prev_shape: shape,
        bits: u32::from(c.quarter) | BIT_ALIVE | 3 << SPECIES_SHIFT,
        look: pack_look(2, 0, false, false),
        fill,
        prev_fill: fill,
        ..GpuInstance::default()
    }
}

/// What the CPU stamps for a case: each cell (x on the ring) with its band.
fn stamped(
    model: &[ModelCell],
    c: &Case,
    view: &cubarium_voxel::VoxelView<'_>,
) -> BTreeSet<((u32, u32, u32), u8)> {
    let top = model.iter().map(|m| m.offset[1]).max().unwrap_or(0);
    let w = i64::from(view.config.width);
    let anchor = Cell {
        x: i64::from(c.anchor.0),
        y: c.anchor.1,
        z: c.anchor.2,
    };
    stamp_plant_turned(model, anchor, c.id, c.quarter, &c.fills, view)
        .into_iter()
        .map(|(cell, m)| {
            let band = match m.tag {
                Tag::Fallen(_) => colours::BANDS - 1,
                _ => colours::band(m.offset[1], top),
            };
            ((cell.x.rem_euclid(w) as u32, cell.y, cell.z), band)
        })
        .collect()
}

/// What the GPU drew for slot `s`: each cell with its band.
fn drawn(out: &LifeRead, s: u32) -> BTreeSet<((u32, u32, u32), u8)> {
    let (a, b) = (
        out.offsets[s as usize] as usize,
        out.offsets[s as usize + 1] as usize,
    );
    (a..b)
        .map(|i| {
            let (xyz, plant, ..) = unpack_cell(out.cells[i]);
            assert_eq!(plant, s, "a cell names its own slot");
            ((xyz[0], xyz[1], xyz[2]), band_of(out.keys[i]))
        })
        .collect()
}

/// RF-W5-PLANTS: settled records leave one cell a voxel; every other cell there (a lost
/// claim, `life_expand.wgsl`'s `claim_voxels`) is leaving, and no voxel is left with none.
fn one_claim_a_voxel(out: &LifeRead) {
    let total = *out.offsets.last().unwrap() as usize;
    let mut kept: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    for c in &out.cells[..total] {
        let (xyz, _, _, dying, _) = unpack_cell(*c);
        *kept.entry(xyz).or_default() += u32::from(!dying);
    }
    assert!(kept.values().all(|&n| n == 1), "one claim a voxel");
}

fn expand(gpu: &Gpu, feed: &mut LifeFeed, dirty: Option<&wgpu::Buffer>) -> LifeRead {
    let mut encoder = gpu.encoder("life test");
    feed.record_expand(gpu, &mut encoder, dirty).unwrap();
    // RF-OUTLINE: the crown edges over the claimed world come with the plant bytes.
    feed.record_plant_bytes(gpu, &mut encoder).unwrap();
    gpu.queue.submit([encoder.finish()]);
    let out = feed.read(gpu).unwrap();
    assert_eq!(
        gpu.take_errors(),
        Vec::<String>::new(),
        "no validation errors"
    );
    out
}

fn compare(
    model: &[ModelCell],
    cases: &[Case],
    view: &cubarium_voxel::VoxelView<'_>,
    out: &LifeRead,
) {
    for c in cases {
        let want = stamped(model, c, view);
        let got = drawn(out, c.slot);
        assert!(
            !want.is_empty() || c.fills.iter().all(|&f| f <= 0.0),
            "a case that stamps something"
        );
        assert_eq!(
            got, want,
            "slot {} id {:#x} anchor {:?} quarter {} fills {:?}",
            c.slot, c.id, c.anchor, c.quarter, c.fills
        );
    }
}

/// Every cell is in exactly one bin, its own brick's, with its cell-in-brick, slot and list
/// index; the offsets climb to the total.
fn check_bins(out: &LifeRead, dims: (u32, u32, u32)) {
    let (bw, bh) = (dims.0.div_ceil(8), dims.1.div_ceil(8));
    let total = *out.offsets.last().unwrap();
    assert_eq!(
        *out.bin_offsets.last().unwrap(),
        total,
        "the bins hold every cell"
    );
    assert!(
        out.bin_offsets.windows(2).all(|w| w[0] <= w[1]),
        "bin offsets climb"
    );
    let mut seen = vec![false; total as usize];
    for b in 0..out.bin_offsets.len() - 1 {
        for e in &out.bin_cells[out.bin_offsets[b] as usize..out.bin_offsets[b + 1] as usize] {
            let index = e[2] as usize;
            assert!(!seen[index], "cell {index} binned twice");
            seen[index] = true;
            let (xyz, plant, ..) = unpack_cell(out.cells[index]);
            let brick = xyz[0] / 8 + bw * (xyz[1] / 8 + bh * (xyz[2] / 8));
            assert_eq!(b as u32, brick, "cell {xyz:?} in its own brick");
            let local = (xyz[0] & 7) | (xyz[1] & 7) << 3 | (xyz[2] & 7) << 6;
            assert_eq!(e[0] & 0x1FF, local);
            assert_eq!(e[0] >> 9 & 7, 1, "a live plant cell's priority");
            assert_eq!(e[0] >> 12, plant);
        }
    }
    assert!(seen.iter().all(|&s| s), "every cell binned");
}

fn cases(dims: (u32, u32, u32)) -> Vec<Case> {
    let (w, h, d) = dims;
    let fills: [&[f64]; 4] = [&[1.0, 1.0], &[0.5, 0.3], &[0.0, 1.0], &[0.7]];
    let anchors = [
        (w - 1, 2, d / 2),
        (0, 2, 0),
        (w / 2, 2, d - 1),
        (1, h - 7, 1),
    ];
    let mut out = Vec::new();
    for q in 0..4u8 {
        for (k, f) in fills.iter().enumerate() {
            let i = u32::from(q) * 4 + k as u32;
            out.push(Case {
                // One slot past the scan's first block.
                slot: if i == 5 { 3000 } else { i * 3 },
                id: 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(u64::from(i) + 1),
                anchor: anchors[(k + usize::from(q)) % anchors.len()],
                quarter: q,
                fills: f.to_vec(),
            });
        }
    }
    out
}

/// The expansion equals the CPU stamp for every turn, fill and band, at both seams of a
/// torus and against a ring's walls; then after a removal and a fill change.
#[test]
fn an_instance_expands_to_exactly_the_stamped_cells() {
    let Some(gpu) = open() else { return };
    for topology in [Topology::Torus, Topology::Ring] {
        // 17 × 4 × 17 bricks: past one scan block.
        let dims = (136, 32, 136);
        let world = air(dims.0, dims.1, dims.2, topology);
        let view = world.view();
        let model = tree();
        let mut lib = ShapeLib::new(keys());
        let top = model.iter().map(|m| m.offset[1]).max().unwrap();
        let id = lib.push(&shape(&model), top, None).unwrap();
        let mut feed = LifeFeed::new(&gpu, dims, topology == Topology::Torus, &lib).unwrap();
        let mut cases = cases(dims);
        feed.upsert(&cases.iter().map(|c| record(c, id)).collect::<Vec<_>>());
        let out = expand(&gpu, &mut feed, None);
        compare(&model, &cases, &view, &out);
        check_bins(&out, dims);
        one_claim_a_voxel(&out);

        // A removal and a fill change land on the next expansion; the rest stay.
        let gone = cases.remove(3);
        feed.remove(&[gone.slot]);
        cases[0].fills = vec![0.25, 0.75];
        feed.upsert(&[record(&cases[0], id)]);
        let out = expand(&gpu, &mut feed, None);
        let (a, b) = (
            out.offsets[gone.slot as usize],
            out.offsets[gone.slot as usize + 1],
        );
        assert_eq!(a, b, "a removed slot draws nothing");
        compare(&model, &cases, &view, &out);
        check_bins(&out, dims);
        one_claim_a_voxel(&out);
    }
}

/// A cell's band is `colours::band` of its height in the model, for every height of models
/// 1 to 120 cells tall.
#[test]
fn a_cell_bands_by_its_height_in_the_model() {
    let Some(gpu) = open() else { return };
    let dims = (16, 128, 16);
    let mut lib = ShapeLib::new(keys());
    let tops: Vec<i32> = (1..=40).chain([47, 63, 64, 99, 120]).collect();
    let mut ids = Vec::new();
    for &top in &tops {
        let cells: Vec<ShapeCell> = (0..=top)
            .map(|dy| ShapeCell {
                offset: [0, dy, 0],
                tag: Tag::Trunk.to_byte(),
                material: 1,
                rank: 0,
            })
            .collect();
        ids.push(lib.push(&cells, top, None).unwrap());
    }
    let mut feed = LifeFeed::new(&gpu, dims, false, &lib).unwrap();
    let records: Vec<GpuInstance> = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let c = Case {
                slot: i as u32,
                id: i as u64,
                anchor: (i as u32 % 16, 0, i as u32 / 16),
                quarter: 0,
                fills: vec![],
            };
            record(&c, id)
        })
        .collect();
    feed.upsert(&records);
    let out = expand(&gpu, &mut feed, None);
    for (i, &top) in tops.iter().enumerate() {
        let got: BTreeMap<u32, u8> = drawn(&out, i as u32)
            .into_iter()
            .map(|((_, y, _), band)| (y, band))
            .collect();
        let want: BTreeMap<u32, u8> = (0..=top)
            .map(|dy| (dy as u32, colours::band(dy, top)))
            .collect();
        assert_eq!(got, want, "a model {top} cells tall");
    }
}

/// A full crown's edges: a crown cell is open toward world −x (glyph bit 0) or +x (bit 1)
/// exactly where the disc has no cell beside it, at every quarter turn (four trees apart, so
/// each disc's world neighbours are its own; RF-OUTLINE's world rule across stands is
/// `cubarium-gpu`'s `outline_tests`). The plant pass's cell word and the volume's bin entry
/// carry the same edges.
#[test]
fn a_crown_cell_is_edged_where_the_crown_ends_along_x() {
    let Some(gpu) = open() else { return };
    let dims = (64, 32, 64);
    let model = tree();
    let mut lib = ShapeLib::new(keys());
    let id = lib.push(&shape(&model), 7, None).unwrap();
    let mut feed = LifeFeed::new(&gpu, dims, true, &lib).unwrap();
    let cases: Vec<Case> = (0..4u8)
        .map(|q| Case {
            slot: u32::from(q),
            id: 77 + u64::from(q),
            anchor: (10 + 12 * u32::from(q), 2, 20),
            quarter: q,
            fills: vec![1.0, 1.0],
        })
        .collect();
    feed.upsert(&cases.iter().map(|c| record(c, id)).collect::<Vec<_>>());
    let out = expand(&gpu, &mut feed, None);
    let mut glyph = BTreeMap::new();
    for e in &out.bin_cells {
        let cell = out.cells[e[2] as usize];
        let (xyz, ..) = unpack_cell(cell);
        assert_eq!((cell[3] >> 27) & 3, (e[1] >> 3) & 3, "{xyz:?}: the cell word's edges are the bin entry's");
        glyph.insert((xyz[0], xyz[1], xyz[2]), (e[1] >> 3) & 7);
    }
    for c in &cases {
        let y = c.anchor.1 + 5;
        let disc: BTreeSet<(u32, u32)> = glyph
            .keys()
            .filter(|&&(x, yy, _)| yy == y && x.abs_diff(c.anchor.0) <= 2)
            .map(|&(x, _, z)| (x, z))
            .collect();
        assert_eq!(
            disc.len(),
            25,
            "quarter {}: the whole layer-0 disc",
            c.quarter
        );
        for &(x, z) in &disc {
            let want = u32::from(!disc.contains(&(x - 1, z)))
                | u32::from(!disc.contains(&(x + 1, z))) << 1;
            assert_eq!(
                glyph[&(x, y, z)],
                want,
                "quarter {} cell ({x}, {y}, {z})",
                c.quarter
            );
        }
    }
}

/// The bricks marked dirty cover every cell an expansion draws, and a brick far from every
/// instance stays clean.
#[test]
fn the_dirty_bricks_cover_every_cell() {
    let Some(gpu) = open() else { return };
    let dims = (136, 32, 136);
    let (bw, bh, bd) = (17u32, 4u32, 17u32);
    let model = tree();
    let mut lib = ShapeLib::new(keys());
    let id = lib.push(&shape(&model), 7, None).unwrap();
    let mut feed = LifeFeed::new(&gpu, dims, true, &lib).unwrap();
    let cases = cases(dims);
    feed.upsert(&cases.iter().map(|c| record(c, id)).collect::<Vec<_>>());
    let words = (bw * bh * bd).div_ceil(32) as u64;
    let dirty = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test dirty"),
        size: words * 4,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let out = expand(&gpu, &mut feed, Some(&dirty));
    let bits = cubarium_gpu::wgpu_backend::life_feed::read_words(&gpu, &dirty, words * 4).unwrap();
    let set = |b: u32| bits[(b / 32) as usize] >> (b % 32) & 1 != 0;
    for c in &out.cells {
        let (xyz, ..) = unpack_cell(*c);
        let b = xyz[0] / 8 + bw * (xyz[1] / 8 + bh * (xyz[2] / 8));
        assert!(set(b), "cell {xyz:?}'s brick {b} is dirty");
    }
    // Column (x 40..48, z 40..48) holds no instance's box.
    assert!(!set(5 + bw * (0 + bh * 5)), "a far brick stays clean");
}
