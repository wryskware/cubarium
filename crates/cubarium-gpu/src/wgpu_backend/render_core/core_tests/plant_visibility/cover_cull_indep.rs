//! COVER-CULL-TESTS (the independent pass on "ground cover is skipped by the card's cull at one
//! sample too"). The law: **every picture of a moving-camera sequence, and its picks, are the
//! same with the cull on and off**, at one sample (the game's Smooth look), also under the
//! study mode `CUBARIUM_SHADE_COST=feedback`; what cannot show is skipped and what can is kept;
//! the instances drawn through the cull's list are the right ones.
//!
//! Oracles, none taken from today's output:
//! - The same sequence drawn by a twin core made the same way with the fine cull off
//!   (`set_cull_fine_plants(false)`: every listed record drawn, the vertex reading the copies
//!   itself), from each core's first picture: no warm-up pictures are shared or skipped.
//! - Hand-worked placement against one parallel camera ("camera A", below): which bricks are
//!   off the picture, behind the hill, at a vine-marked tile or behind a vine.
//! - What is drawn is read back from what the draw calls consume: the camera's records after
//!   the cull and the cull's list of kept instances (`culled_remap`), each instance named by
//!   its own world place, decoded from the copies and the arena (`rcore_fine.wgsl`'s
//!   `fineCameraEntry`). The kept instances' copy references (`fineRefsOut`, what the vertex now
//!   reads) have no test accessor: they are checked through the picture and the picks, with a
//!   fixture where every drawn entry's kept number differs from its instance number.
//!
//! Runs apart (switches are read once a process):
//! - `CUBARIUM_SHADE_COST=feedback`: `walk_under_vine_feedback_draws_the_cull_off_picture`.
//! - `CUBARIUM_FINE_ENTRIES=40`: `a_full_list_draws_the_cull_off_picture`.
//!
//! A child of `plant_visibility` (its audit fixture, whose plant feed gives the cull its
//! terrain tiles); GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use super::super::temporal::SETTINGS;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::fine_skin::{MeshVoxel, model_from_voxels_in};
use crate::frig::IDENTITY;
use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::temporal::Settings;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, meadow::GroundPaint};
use std::collections::BTreeSet;

// --- the world --------------------------------------------------------------------------------
//
// Camera A: parallel, looking along +z with its rays from z -2, a quarter voxel a pixel: the
// picture (96 x 64) is x 8..32 and y 4..20; an 8x8 depth tile is 2 x 2 voxels (tile column c is
// x 8 + 2c .. 10 + 2c, tile row r is y 20 - 2r .. 18 - 2r); the two-pixel margin is half a
// voxel. The ring is 40 voxels round x.
//
// The terrain: a floor (y 0..2); a hill at z 8..10 over x 8..26, its top at y 16, so camera A
// sees its face in tile columns 0..8 and rows 2..7. A vine column on the hill's face (x 12,
// y 5..10, z 7): tile column 2, rows 5..7 hold vine pixels. Two vine sheets standing alone at
// z 4, y 4..9: S1 over x 27..29 with nothing beyond it, S2 over x 30..32 with a wall behind it
// (z 20, y 2..12).

const RING: f32 = W as f32;

fn camera_a() -> CoreView {
    parallel([20.0, 12.0, 18.0], false, 0.25)
}

fn terrain() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 8..26 {
        for y in 2..16 {
            for z in 8..10 {
                s.solid(x, y, z, 2);
            }
        }
    }
    for y in 5..10 {
        s.part(12, y, 7, PART_CROWN_HEART);
    }
    for x in 27..32 {
        for y in 4..9 {
            s.part(x, y, 4, PART_CROWN_HEART);
        }
    }
    for x in 30..32 {
        for y in 2..12 {
            s.solid(x, y, 20, 2);
        }
    }
    s
}

/// A tree at quarter voxels: a trunk a voxel tall, a crown 1.5 x 1 x 1.5 over it, centred on the
/// root cell's middle (the first pass's).
fn tree(name: &str, rgb: [f32; 3]) -> Model {
    let mut cells = Vec::new();
    for y in 0..4 {
        for x in 2..4 {
            for z in 2..4 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 4..8 {
        for x in 0..6 {
            for z in 0..6 {
                cells.push(([x, y, z], 1u16, 0u8));
            }
        }
    }
    let mut m = Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: rgb, emit: None }],
    )
    .unwrap();
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

/// A cover brick: `wide` quarter voxels wide, one voxel tall, a quarter deep.
fn brick(name: &str, wide: i32, rgb: [f32; 3]) -> Model {
    Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..4).flat_map(move |y| (0..wide).map(move |x| ([x, y, 0], 0, y as u8)))),
        vec![Colour { base: rgb, emit: None }],
    )
    .unwrap()
}

/// An animal: a skinned block a voxel a side, every voxel on bone 0.
fn animal() -> Model {
    let voxels: Vec<MeshVoxel> = (0..4)
        .flat_map(|x| (0..4).flat_map(move |y| (0..4).map(move |z| MeshVoxel { p: [x, y, z], srgb: [200, 90, 40], inf: [(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)] })))
        .collect();
    model_from_voxels_in("cover-cull indep animal", &voxels, 0.25, 1, None).unwrap()
}

/// A building: a plain block a voxel a side.
fn house() -> Model {
    let cells = (0..4).flat_map(|x| (0..4).flat_map(move |y| (0..4).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "cover-cull indep house".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.6, 0.6, 0.7], emit: None }],
    )
    .unwrap()
}

const TREE: usize = 0;
const BRICK: usize = 1;
const TUFT: usize = 2;
const ANIMAL: usize = 3;
const HOUSE: usize = 4;

fn models() -> Vec<Model> {
    vec![
        tree("cover-cull indep tree", [0.2, 0.75, 0.3]),
        brick("cover-cull indep brick", 4, [0.8, 0.8, 0.1]),
        brick("cover-cull indep tuft", 2, [0.9, 0.3, 0.6]),
        animal(),
        house(),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    Plant,
    Cover,
    Sphere,
}

/// What camera A must do with an entry, at one sample on the mesh path once settled.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    Drawn,
    /// Off the picture: skipped in every view (the ray primary too).
    Off,
    /// Behind the hill: skipped where the terrain's tiles may skip it.
    Behind,
}
use Want::{Behind, Drawn, Off};

#[derive(Clone, Debug)]
struct Case {
    name: &'static str,
    class: Class,
    at: [f32; 3],
    want: Want,
}

/// The grown plants (feed slot = index): a root and what camera A does with it.
fn plants() -> Vec<Case> {
    vec![
        // Crown x 10.75..12.25, y 5..6, in front of the hill.
        Case { name: "plant in the picture", class: Class::Plant, at: [11.0, 4.0, 2.0], want: Drawn },
        // Crown x 20.75..22.25, y 9..10, z 16: tiles of columns 6 and 7, rows 4..5: the hill.
        Case { name: "plant behind the hill", class: Class::Plant, at: [21.0, 8.0, 16.0], want: Behind },
    ]
}

/// The layer-A entries, in the scene's order: 22 bricks of one model (one record of more than
/// 16, the hidden and off-picture ones mixed before the shown ones), then the animals and
/// buildings. A brick's faces are x..x+1, y..y+1; its box reaches about 0.4 past its sides.
fn others() -> Vec<Case> {
    let b = |name, at, want| Case { name, class: Class::Cover, at, want };
    let s = |name, at, want| Case { name, class: Class::Sphere, at, want };
    vec![
        // Rect x 8.1..10.9, y 6.5..8.5: tile columns 0..1, rows 5..6, behind the hill.
        b("brick behind the hill (9, 7)", [9.0, 7.0, 16.0], Behind),
        // Box to x 6.4: 1.6 voxels past the left edge.
        b("brick off the left edge", [5.0, 10.0, 3.0], Off),
        b("brick over the hill (9.5, 17)", [9.5, 17.0, 3.0], Drawn),
        b("brick behind the hill (17, 7)", [17.0, 7.0, 16.0], Behind),
        // Box from x 33.6: 1.6 voxels past the right edge.
        b("brick off the right edge", [34.0, 10.0, 3.0], Off),
        b("brick over the hill (13.5, 18.5)", [13.5, 18.5, 3.0], Drawn),
        // Behind the hill, its rect x 11.3..14.2 over tile column 2's vine rows 5..6.
        b("brick behind the hill at the vine column", [12.25, 6.5, 16.0], Drawn),
        b("brick behind the hill (20, 11)", [20.0, 11.0, 16.0], Behind),
        // Faces from y 22.5: 2.5 voxels above the top edge.
        b("brick off the top edge", [20.0, 22.5, 3.0], Off),
        b("brick over the hill (17, 17)", [17.0, 17.0, 3.0], Drawn),
        // Behind sheet S1, nothing beyond: it shows through the vines.
        b("brick behind the lone vine sheet", [27.5, 5.5, 16.0], Drawn),
        // Rect x 22.1..24.9: tile columns 7..8, behind the hill.
        b("brick behind the hill (23, 7)", [23.0, 7.0, 14.0], Behind),
        // Faces to y 3: a voxel below the bottom edge.
        b("brick off the bottom edge", [20.0, 2.0, 3.0], Off),
        b("brick over the hill (21, 18.5)", [21.0, 18.5, 3.0], Drawn),
        // Behind sheet S2 and in front of the wall beyond it.
        b("brick behind a vine, in front of the terrain", [30.5, 5.5, 14.0], Drawn),
        b("brick behind the hill (17.5, 11)", [17.5, 11.0, 22.0], Behind),
        b("second brick off the left edge", [4.0, 15.0, 3.0], Off),
        b("brick over the hill (25, 17)", [25.0, 17.0, 3.0], Drawn),
        b("brick behind the hill (10, 11)", [10.0, 11.0, 18.0], Behind),
        b("second brick off the right edge", [35.0, 6.0, 3.0], Off),
        b("brick before the hill (16, 12)", [16.0, 12.0, 3.0], Drawn),
        b("brick before the hill (24, 12)", [24.0, 12.0, 3.0], Drawn),
        // The lister's sphere (radius 4.87 round pos + (-0.5, 0.5, 0.5), as it writes it):
        // x 15.1..24.9, y 4.6..14.4, nearest z 11.6 (16.6): rounded out by the margin, tile
        // columns 3..8 and rows 2..7, the hill's face in every one, clear of the vine column.
        s("animal behind the hill", [20.5, 9.0, 16.0], Behind),
        s("building behind the hill", [20.5, 9.0, 21.0], Behind),
        s("animal in the picture", [19.5, 4.5, 2.0], Drawn),
        // Behind sheet S1, in front of the brick behind it, sharing its tiles.
        s("animal behind the lone vine sheet", [28.0, 5.0, 10.0], Drawn),
        s("building in the picture", [23.0, 4.5, 2.0], Drawn),
    ]
}

fn cases() -> Vec<Case> {
    let mut all = plants();
    all.extend(others());
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            if a.class == b.class {
                assert!(wrapped(a.at, b.at) > 2.5, "fixture: {} and {} too close to tell apart", a.name, b.name);
            }
        }
    }
    all
}

fn meadow(at: [f32; 3], still: bool) -> FinePlace {
    FinePlace::Meadow { pos: at, layered: true, still }
}

/// The scene's instances (the cases' order), the animals at `shift` along x (moving animals).
fn instances(shift: f32) -> Vec<FineInstance> {
    let mut out = Vec::new();
    for (slot, c) in plants().iter().enumerate() {
        out.push(FineInstance {
            key: 0x2C_0000 + slot as u64,
            model: TREE,
            place: FinePlace::Grown {
                root: c.at, quarter: 0, plant: Some(slot as u32), exponent: 1.0, top: 2.0,
                morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) },
            },
        });
    }
    for (i, c) in others().iter().enumerate() {
        let key = 0x2D_0000 + i as u64;
        let place = match c.class {
            Class::Cover => meadow(c.at, true),
            _ if c.name.starts_with("animal") => {
                FinePlace::Posed { pos: [c.at[0] + shift, c.at[1], c.at[2]], heading: 0.0, first: 0, count: 1 }
            }
            _ => FinePlace::Building { pos: c.at, heading: 0.0 },
        };
        let model = match c.class {
            Class::Cover => BRICK,
            _ if c.name.starts_with("animal") => ANIMAL,
            _ => HOUSE,
        };
        out.push(FineInstance { key, model, place });
    }
    out
}

fn scene(instances: Vec<FineInstance>) -> FineScene {
    FineScene { models: models(), instances, level: Some(0), ..Default::default() }
}

fn wrapped(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = (a[0] - b[0]).rem_euclid(RING);
    let dx = dx.min(RING - dx);
    (dx * dx + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The audit's rig with the terrain (vine cells marked) and the plant feed (a stand at each
/// grown plant's root, and the coarse cells the cull's tiles take). `None` without a device or
/// indirect first instances, or with the entry cull switched off.
fn world() -> Option<(Audit, LifeDraw)> {
    let mut audit = Audit::new()?;
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return None;
    }
    if !crate::wgpu_backend::life_feed::entry_cull_on() {
        eprintln!("skipped: CUBARIUM_FINE_ENTRY_CULL=0");
        audit.finish();
        return None;
    }
    let mut feed: Vec<Plant> = plants().iter().map(|c| stand(wood(c.at.map(|v| v as u32)), 0.0)).collect();
    feed.push(Plant { cells: (0..PIC.0.div_ceil(8)).flat_map(|x| (0..PIC.1.div_ceil(8)).map(move |z| wood([x, 0, z]))).collect(), tip: 0.0 });
    let draw = audit.publish(&feed);
    let blue = [0.1, 0.2, 0.7];
    audit.rig.load_style(&terrain(), VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    Some((audit, draw))
}

/// A fresh core over the audit's rig: the terrain's meshes, the meadow (the weather's wind,
/// `wind` None, as the game), the fine scene; the fine cull `cull`.
fn core(audit: &Audit, draw: &LifeDraw, fine: FineScene, wind: Option<f32>, cull: bool) -> RenderCore {
    let gpu = &audit.rig.gpu;
    let mut core = audit.rig.core();
    core.set_presentation_seconds(Some(f64::from(CLOCK)));
    core.set_life_draw(Some(draw.clone()));
    core.rebuild_bricks(gpu).unwrap();
    core.sync_meshes(gpu, &audit.rig.r, &terrain().cells).unwrap();
    core.set_meadow(gpu, &[GroundPaint { site: [20, 1, 2], rgba: 0xff33_8833 }], wind, true).unwrap();
    core.set_fine(gpu, &audit.rig.r, Some(fine)).unwrap();
    core.set_fine_poses(vec![IDENTITY]);
    core.set_fine_shadows(true);
    core.set_cull_fine_plants(cull);
    core
}

/// The cull-on and cull-off twins.
fn twins(audit: &Audit, draw: &LifeDraw, fine: &FineScene, wind: Option<f32>) -> [RenderCore; 2] {
    [core(audit, draw, fine.clone(), wind, true), core(audit, draw, fine.clone(), wind, false)]
}

fn look(primary: Primary, temporal: Option<Settings>) -> CoreLook {
    CoreLook { primary, temporal, life: true, water: false, haze: false, ..plain() }
}

fn smooth(ratio: f32) -> CoreLook {
    look(Primary::Mesh { samples: 1 }, Some(Settings { render_ratio: ratio, ..SETTINGS }))
}

/// The picture and every pick the same; else what differs.
fn difference(off: &Shot, on: &Shot) -> Option<String> {
    let rgba = changes(&off.rgba, &on.rgba, 4);
    let picks: Vec<usize> = off.surface.iter().zip(&on.surface).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(i)).collect();
    if rgba.is_empty() && picks.is_empty() {
        return None;
    }
    let at = |i: usize| (i as u32 % PIC.0, i as u32 / PIC.0);
    Some(format!(
        "{} colour pixels and {} picks differ (first colour at {:?}, first pick at {:?}: off {:?}, on {:?})",
        rgba.len(), picks.len(), rgba.first().map(|&i| at(i)), picks.first().map(|&i| at(i)),
        picks.first().map(|&i| off.surface[i]), picks.first().map(|&i| on.surface[i]),
    ))
}

// --- what the last picture's camera records drew -----------------------------------------------

type Record = [u32; 5];

struct Listed {
    instance: u32,
    class: Class,
    at: [f32; 3],
    /// A cover copy's reference has its high bit clear (the cull may box it).
    settled: bool,
    /// An ordinary layer-A entry's sphere as the lister wrote it (middle, radius).
    sphere: Option<[f32; 4]>,
}

struct Reading {
    listed: Vec<Listed>,
    kept: BTreeSet<u32>,
    /// Layer A's records before and after the cull, and the instances each draws after it.
    a_records: Vec<(Record, Record, Vec<u32>)>,
    /// The cull's list of kept instances (`None`: the records were not the entry cull's).
    remap: Option<Vec<u32>>,
}

fn records(words: &[u32], from: u64, to: u64) -> Vec<Record> {
    words[from as usize / 4..to as usize / 4].chunks_exact(5).map(|a| [a[0], a[1], a[2], a[3], a[4]]).collect()
}

fn f(w: u32) -> f32 {
    f32::from_bits(w)
}

/// What the last picture's culled camera records drew (`None`: no record was culled).
fn drawn(rig: &Rig, core: &RenderCore) -> Option<Reading> {
    let gpu = &rig.gpu;
    let fine = core.fine.as_ref()?;
    let plant = core.culled_plant_args();
    let cover = core.culled_cover_args();
    let culled = plant.map(|p| p.0).or(cover.map(|c| c.0))?;
    let plant_bytes = plant.map_or(0, |p| p.1);
    let (a_from, a_to) = cover.map_or((plant_bytes, plant_bytes), |(_, o, n)| (o, o + n));
    let src = read_words(gpu, fine.camera_args(), a_to).unwrap();
    let out = read_words(gpu, culled, a_to).unwrap();
    let (p_src, a_src) = (records(&src, 0, plant_bytes), records(&src, a_from, a_to));
    let (p_out, a_out) = (records(&out, 0, plant_bytes), records(&out, a_from, a_to));
    let remap = core.culled_remap().map(|list| {
        let n = p_out.iter().chain(&a_out).map(|a| a[4] + a[1]).max().unwrap_or(0).max(1);
        read_words(gpu, list, 4 * u64::from(n)).unwrap()
    });
    let through = |a: &Record| -> Vec<u32> { (a[4]..a[4] + a[1]).map(|i| remap.as_ref().map_or(i, |l| l[i as usize])).collect() };
    let kept: BTreeSet<u32> = p_out.iter().chain(&a_out).flat_map(|a| through(a)).collect();
    let a_records = a_src.iter().zip(&a_out).map(|(s, o)| (*s, *o, through(o))).collect();

    let runs = |rs: &[Record]| rs.iter().flat_map(|a| a[4]..a[4] + a[1]).collect::<BTreeSet<u32>>();
    let (p_inst, a_inst) = (runs(&p_src), runs(&a_src));
    let last = p_inst.iter().chain(&a_inst).max().copied()?;
    let [arena, copies, _] = fine.written_buffers();
    let head = read_words(gpu, copies, 16 * (u64::from(last) + 3)).unwrap();
    let reference = |i: u32| -> [u32; 4] { std::array::from_fn(|k| head[4 * (2 + i as usize) + k]) };
    let params_w = head[7];
    let mut named: Vec<(u32, Class, u32, bool)> = p_inst.iter().map(|&i| (i, Class::Plant, reference(i)[0], true)).collect();
    for &i in &a_inst {
        let r = reference(i);
        if r[1] == u32::MAX {
            named.push((i, Class::Sphere, r[0], true));
        } else {
            named.push((i, Class::Cover, r[0], r[1] & 0x8000_0000 == 0));
        }
    }
    let rows = named.iter().filter(|n| n.1 != Class::Cover).map(|n| n.2).max();
    let arena_words = rows.map(|r| read_words(gpu, arena, 16 * (4096 + 20 * (u64::from(r) + 1))).unwrap());
    let cover_end = named.iter().filter(|n| n.1 == Class::Cover).map(|n| params_w + 3 * n.2 + 3).max();
    let cover_words = cover_end.map(|n| read_words(gpu, copies, 16 * u64::from(n)).unwrap());
    let listed = named
        .into_iter()
        .map(|(instance, class, row, settled)| {
            let sphere = (class == Class::Sphere).then(|| {
                let w = arena_words.as_ref().unwrap();
                let at = 4 * (4096 + 20 * row + 18) as usize;
                [f(w[at]), f(w[at + 1]), f(w[at + 2]), f(w[at + 3])]
            });
            let at = if class == Class::Cover {
                let w = cover_words.as_ref().unwrap();
                let at = 4 * (params_w + 3 * row) as usize;
                let r = reference(instance);
                [f(w[at]) + f(r[2]), f(w[at + 1]), f(w[at + 2]) + f(r[3])]
            } else {
                let w = arena_words.as_ref().unwrap();
                let at = 4 * (4096 + 20 * row) as usize;
                [f(w[at]), f(w[at + 1]), f(w[at + 2])]
            };
            Listed { instance, class, at, settled, sphere }
        })
        .collect();
    Some(Reading { listed, kept, a_records, remap })
}

impl Reading {
    /// The case a listed instance stands for (nearest of its class, within 1.25 round the ring).
    fn case_of<'a>(&self, cases: &'a [Case], l: &Listed) -> Option<&'a Case> {
        cases
            .iter()
            .filter(|c| c.class == l.class)
            .min_by(|a, b| wrapped(a.at, l.at).total_cmp(&wrapped(b.at, l.at)))
            .filter(|c| wrapped(c.at, l.at) < 1.25)
    }

    /// The listed instances standing for `name`.
    fn of(&self, cases: &[Case], name: &str) -> Vec<&Listed> {
        self.listed.iter().filter(|l| self.case_of(cases, l).is_some_and(|c| c.name == name)).collect()
    }

    /// Whether any listed copy of `name` is drawn (`None`: none is listed).
    fn drawn(&self, cases: &[Case], name: &str) -> Option<bool> {
        let ids = self.of(cases, name);
        (!ids.is_empty()).then(|| ids.iter().any(|l| self.kept.contains(&l.instance)))
    }

    /// The names of the cover cases listed and skipped.
    fn skipped_cover(&self, cases: &[Case]) -> BTreeSet<&'static str> {
        self.listed
            .iter()
            .filter(|l| l.class == Class::Cover && !self.kept.contains(&l.instance))
            .filter_map(|l| self.case_of(cases, l).map(|c| c.name))
            .collect()
    }
}

/// Each case of `pick` against camera A's verdict `want` (Drawn: listed and drawn; else not
/// drawn); the failures.
fn check(cases: &[Case], d: &Reading, pick: impl Fn(&Case) -> bool, want: impl Fn(&Case) -> bool) -> Vec<String> {
    let mut bad = Vec::new();
    for c in cases.iter().filter(|c| pick(c)) {
        let should = want(c);
        match (should, d.drawn(cases, c.name)) {
            (true, Some(true)) | (false, Some(false)) | (false, None) => {}
            (true, None) => bad.push(format!("{} at {:?}: not listed (fixture)", c.name, c.at)),
            (true, Some(false)) => bad.push(format!("{} at {:?}: must be drawn, the records skip it", c.name, c.at)),
            (false, Some(true)) => bad.push(format!("{} at {:?}: must be skipped, the records draw it", c.name, c.at)),
        }
    }
    bad
}

// --- the moving cameras ----------------------------------------------------------------------------

/// A seeded walk of `n` views: parallel views near camera A sliding by fractions of a tile
/// (so the tiles, the vine tiles and the picture's edges move across the bricks), then a
/// perspective walk round the hill. Each step is small enough that most keep history.
fn walk(seed: u64, n: usize) -> Vec<(String, CoreView)> {
    let mut s = seed;
    let mut u = || {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut out = Vec::new();
    let (mut x, mut y, mut vpp) = (20.0f32, 12.0f32, 0.18f32);
    let parallel_n = n * 2 / 3;
    for i in 0..parallel_n {
        x = (x + (u() - 0.5) * 1.6).clamp(17.0, 23.0);
        y = (y + (u() - 0.5) * 0.8).clamp(11.0, 13.0);
        // From an eighth of a voxel a pixel (a brick drawn whole) to a quarter (camera A).
        vpp = (vpp * 2f32.powf((u() - 0.5) * 0.6)).clamp(0.12, 0.26);
        out.push((format!("walk {i}: parallel at ({x:.3}, {y:.3}), {vpp:.4} a pixel"), parallel([x, y, 18.0], false, vpp)));
    }
    let (mut fx, mut yaw, mut pitch, mut zoom) = (20.0f32, 0.0f32, 15.0f32, 26.0f32);
    for i in parallel_n..n {
        fx = (fx + (u() - 0.5) * 3.0).clamp(14.0, 26.0);
        yaw += (u() - 0.5) * 16.0;
        pitch = (pitch + (u() - 0.5) * 10.0).clamp(2.0, 40.0);
        zoom = (zoom * 2f32.powf((u() - 0.5) * 0.4)).clamp(14.0, 40.0);
        let label = format!("walk {i}: perspective at {fx:.3}, yaw {yaw:.2}, pitch {pitch:.2}, zoom {zoom:.2}");
        out.push((label, perspective([fx, 8.0, 12.0], yaw, pitch, zoom)));
    }
    out
}

/// A sequence drawn by the twins, picture by picture with the clock running (the plants' sway,
/// the meadow's wind and the temporal history all move): each picture of the cull-on core
/// against the cull-off one, from the first. Returns the failures and, for each picture, the
/// cover cases the cull-on core skipped (`None`: its records were not the entry cull's).
fn run_sequence(
    audit: &mut Audit, cores: &mut [RenderCore; 2], views: &[(String, CoreView)], look: CoreLook,
    moving: Option<&dyn Fn(usize) -> Vec<FineInstance>>, mut bare: Option<&mut RenderCore>,
) -> (Vec<String>, Vec<Option<BTreeSet<&'static str>>>, Vec<usize>) {
    let cases = cases();
    let mut failures = Vec::new();
    let mut skips = Vec::new();
    let mut shown = Vec::new();
    for (k, (label, view)) in views.iter().enumerate() {
        audit.rig.run_clock(k as u32 + 1);
        let seconds = f64::from(CLOCK) + 0.15 * k as f64;
        for core in cores.iter_mut().chain(bare.as_deref_mut()) {
            core.set_presentation_seconds(Some(seconds));
            core.set_meadow_clock(seconds);
            if let Some(m) = moving {
                core.set_fine_instances(m(k), Default::default(), Some(0));
            }
        }
        let on = audit.rig.shot(&mut cores[0], view, look);
        let reading = drawn(&audit.rig, &cores[0]);
        let off = audit.rig.shot(&mut cores[1], view, look);
        if let Some(why) = difference(&off, &on) {
            failures.push(format!("picture {k} ({label}): {why}"));
        }
        if let Some(b) = bare.as_deref_mut() {
            let without = audit.rig.shot(b, view, look);
            shown.push(changes(&without.rgba, &off.rgba, 4).len());
        }
        skips.push(reading.filter(|r| r.remap.is_some()).map(|r| r.skipped_cover(&cases)));
    }
    (failures, skips, shown)
}

// --- 1. the same picture at one sample, every picture of a sequence -------------------------------

const WALK_SEED: u64 = 0xC0_7E2C_0011;

/// Requirement 1 (and 2 when run under the study mode). The scene: 22 settled cover bricks in
/// one record (behind the hill, off each edge, over and before the hill, at the vine column,
/// behind the lone vine sheet and behind the sheet with the wall beyond), two grown plants, two
/// animals and two buildings, on a floor with the hill. A seeded walk of 30 pictures (20
/// parallel slides by fractions of a tile, then 10 perspective views) under Smooth (one sample,
/// the temporal resolve's jitter), at render ratios 1 and 1.5; each picture and every pick of
/// the cull-on core equals the cull-off twin's, from the first picture. The cull must have run
/// and skipped cover bricks on most pictures, else the walk did not test the change.
fn smooth_walk_matches(mode: &str) -> Vec<Vec<Option<BTreeSet<&'static str>>>> {
    let Some((mut audit, draw)) = world() else { return Vec::new() };
    let views = walk(WALK_SEED, 30);
    let fine = scene(instances(0.0));
    let mut failures = Vec::new();
    let mut all_skips = Vec::new();
    for ratio in [1.0, 1.5] {
        let mut cores = twins(&audit, &draw, &fine, None);
        let no_bricks: Vec<FineInstance> = instances(0.0).into_iter().filter(|i| i.model != BRICK).collect();
        let mut bare = core(&audit, &draw, scene(no_bricks), None, false);
        let (bad, skips, shown) = run_sequence(&mut audit, &mut cores, &views, smooth(ratio), None, Some(&mut bare));
        eprintln!("{mode}, ratio {ratio}: pixels the bricks change in each cull-off picture: {shown:?}");
        assert!(shown.iter().filter(|&&n| n > 0).count() * 2 >= views.len(), "fixture: the bricks show in too few pictures: {shown:?}");
        failures.extend(bad.into_iter().map(|b| format!("{mode}, Smooth at ratio {ratio}: {b}")));
        let ran = skips.iter().filter(|s| s.is_some()).count();
        let skipped = skips.iter().filter(|s| s.as_ref().is_some_and(|s| !s.is_empty())).count();
        eprintln!("{mode}, ratio {ratio}: the entry cull ran on {ran} of {} pictures, skipped cover on {skipped} (seed {WALK_SEED:#x})", views.len());
        for (k, s) in skips.iter().enumerate() {
            eprintln!("  picture {k}: {s:?}");
        }
        assert!(ran * 4 >= views.len() * 3, "{mode}: the entry cull ran on only {ran} of {} pictures: the walk did not test it", views.len());
        assert!(skipped * 2 >= views.len(), "{mode}: cover was skipped on only {skipped} of {} pictures: the walk did not test the change", views.len());
        all_skips.push(skips);
    }
    assert!(failures.is_empty(), "the cull changed the picture (walk seed {WALK_SEED:#x}):\n{}", failures.join("\n"));
    audit.finish();
    all_skips
}

#[test]
fn every_picture_of_a_smooth_walk_is_the_cull_off_picture() {
    let mode = if crate::wgpu_backend::mesh_core::vine_feedback() { "feedback" } else { "default shade cost" };
    let skips = smooth_walk_matches(mode);
    if skips.is_empty() {
        return;
    }
    // The tiles must have skipped bricks behind the hill at one sample (else only the edges
    // were tested): some picture of the parallel slide skips one.
    let behind: BTreeSet<&str> = others().into_iter().filter(|c| c.class == Class::Cover && c.want == Behind).map(|c| c.name).collect();
    assert!(
        skips.iter().flatten().flatten().any(|s| s.iter().any(|n| behind.contains(n))),
        "fixture: no brick behind the hill was skipped on any picture"
    );
}

// --- 2. the same under the vine-feedback study mode ---------------------------------------------------

/// Requirement 2, run with `CUBARIUM_SHADE_COST=feedback` (skipped with a note otherwise): the
/// walk of requirement 1 with the figures' vine-tile requests live, the animal behind the lone
/// sheet sharing the brick's vine tiles in front of it. Each picture equals the cull-off one,
/// and the walk must hold a brick skipped on one picture and drawn on the next (the case the
/// requests could break).
#[test]
fn walk_under_vine_feedback_draws_the_cull_off_picture() {
    if !crate::wgpu_backend::mesh_core::vine_feedback() {
        eprintln!("skipped: run with CUBARIUM_SHADE_COST=feedback");
        return;
    }
    let skips = smooth_walk_matches("feedback");
    let mut flips = Vec::new();
    for run in &skips {
        for (k, pair) in run.windows(2).enumerate() {
            if let [Some(a), Some(b)] = pair {
                flips.extend(a.difference(b).map(|n| format!("{n}: skipped on picture {k}, drawn on {}", k + 1)));
            }
        }
    }
    eprintln!("bricks skipped then drawn: {flips:?}");
    assert!(!flips.is_empty(), "fixture: no brick was skipped on one picture and drawn on the next");
}

// --- 3. skipped and kept at one sample ------------------------------------------------------------------

/// Requirement 3, camera A at one sample on the mesh path (no temporal resolve), the twins from
/// their first picture, and a third core without the bricks. Picture 0: the bricks are not yet
/// settled: any the culled records list is drawn (an unsettled brick has no box), and the
/// picture is the cull-off one. Pictures 1 and 2 (settled): every brick is listed (so the card
/// is what tests it); the bricks off each edge and behind the hill are skipped; the bricks over
/// and before the hill, the one behind the hill at the vine column (it touches vine-marked
/// tiles), the one behind the lone sheet and the one behind the other sheet, in front of its
/// wall, are drawn. Every picture is the cull-off one, and the bricks show in it (it differs
/// from the picture without them), else the law tests nothing.
#[test]
fn at_one_sample_the_hidden_bricks_are_skipped_and_the_rest_kept() {
    let Some((audit, draw)) = world() else { return };
    let cases = cases();
    let mut cores = twins(&audit, &draw, &scene(instances(0.0)), None);
    let no_bricks: Vec<FineInstance> = instances(0.0).into_iter().filter(|i| i.model != BRICK).collect();
    let mut bare = core(&audit, &draw, scene(no_bricks), None, false);
    let one = look(Primary::Mesh { samples: 1 }, None);
    let mut bad = Vec::new();
    for k in 0..3 {
        let on = audit.rig.shot(&mut cores[0], &camera_a(), one);
        let d = drawn(&audit.rig, &cores[0]).expect("the camera's records were culled");
        let off = audit.rig.shot(&mut cores[1], &camera_a(), one);
        let without = audit.rig.shot(&mut bare, &camera_a(), one);
        let shown = changes(&without.rgba, &off.rgba, 4).len();
        eprintln!("picture {k}: the bricks change {shown} pixels of the cull-off picture");
        assert!(shown > 0, "fixture: picture {k}: the bricks show in the picture");
        if let Some(why) = difference(&off, &on) {
            bad.push(format!("picture {k}: {why}"));
        }
        assert!(d.remap.is_some(), "picture {k}: the entry cull ran");
        let bricks: Vec<&Listed> = d.listed.iter().filter(|l| l.class == Class::Cover && d.case_of(&cases, l).is_some()).collect();
        if k == 0 {
            eprintln!("picture 0: {} bricks in the culled records, {} of them unsettled", bricks.len(), bricks.iter().filter(|l| !l.settled).count());
            for l in bricks.iter().filter(|l| !l.settled) {
                if !d.kept.contains(&l.instance) {
                    bad.push(format!("picture 0: {} (unsettled) is skipped", d.case_of(&cases, l).unwrap().name));
                }
            }
        } else {
            assert!(bricks.iter().all(|l| l.settled), "fixture: every brick is settled by picture {k}");
            for c in cases.iter().filter(|c| c.class == Class::Cover) {
                if d.drawn(&cases, c.name).is_none() {
                    bad.push(format!("fixture: picture {k}: {} is not listed, so the card never tests it", c.name));
                }
            }
            bad.extend(check(&cases, &d, |c| c.class == Class::Cover, |c| c.want == Drawn).into_iter().map(|b| format!("picture {k}: {b}")));
        }
    }
    // The law's strength for the kept bricks: a cull that skipped one that shows would change
    // the picture. Each of these taken out of the scene changes camera A's cull-off picture.
    for name in ["brick behind the lone vine sheet", "brick behind a vine, in front of the terrain", "brick over the hill (17, 17)"] {
        let at = others().iter().position(|c| c.name == name).unwrap() + plants().len();
        let mut fewer = instances(0.0);
        fewer.remove(at);
        let mut without = core(&audit, &draw, scene(fewer), None, false);
        let full = audit.rig.shot(&mut cores[1], &camera_a(), one);
        audit.rig.shot(&mut without, &camera_a(), one);
        let lacking = audit.rig.shot(&mut without, &camera_a(), one);
        let n = changes(&full.rgba, &lacking.rgba, 4).len();
        eprintln!("{name}: taking it out changes {n} pixels of camera A's picture");
        if n == 0 {
            bad.push(format!("fixture: {name} does not show in camera A's picture, so a wrong skip of it would not be seen"));
        }
    }
    assert!(bad.is_empty(), "camera A at one sample:\n{}", bad.join("\n"));
    audit.finish();
}

/// Requirement 3, the wind: a closer camera (an eighth of a voxel a pixel, the picture x 14..26
/// and y 10..18, where a quarter-voxel tuft is drawn), tufts that lean in the wind (`still`
/// false) placed past its left and right edges by 1, 2, 3 and 8 pixels (their faces at rest),
/// each in a band of rows of its own, and the same tufts still. A tuft is seen when the
/// cull-off picture with the tufts differs from the one without them in its band (no sun
/// shadows). Over eight pictures of a running clock: some windy tuft must be seen whose still
/// twin never is (the wind carried it in); every picture with the cull on equals the cull-off
/// one; every windy tuft seen is drawn, and is settled (so the cull gave it a box); and the
/// still tufts 8 pixels (a voxel) out, their box about 0.4 voxels past the faces and the
/// margin a quarter, are skipped.
#[test]
fn a_tuft_the_wind_carries_into_the_picture_is_drawn() {
    let Some((mut audit, draw)) = world() else { return };
    let (left_x, right_x, top_y, ppv) = (14.0f32, 26.0f32, 18.0f32, 8.0f32);
    let view = parallel([20.0, 14.0, 18.0], false, 1.0 / ppv);
    let bands = [16.5f32, 14.5, 12.5, 10.5];
    let gaps = [1.0f32, 2.0, 3.0, 8.0];
    let tufts = |still: bool| -> Vec<(String, f32, FineInstance)> {
        let mut out = Vec::new();
        for (i, (&y, &g)) in bands.iter().zip(&gaps).enumerate() {
            // Left: faces x..x+0.5 end g pixels before the left edge; right: they start g past.
            for (side, x) in [("left", left_x - 0.5 - g / ppv), ("right", right_x + g / ppv)] {
                let key = 0x2E_0000 + 2 * i as u64 + u64::from(side == "right");
                out.push((format!("{side} tuft {g} pixels out"), y, FineInstance { key, model: TUFT, place: meadow([x, y, 3.0], still) }));
            }
        }
        out
    };
    // One brick in the open, so the meadow's list is never empty.
    let base = || vec![FineInstance { key: 0x2E_1000, model: BRICK, place: meadow([19.5, 13.0, 3.0], true) }];
    let with = |still: bool| -> Vec<FineInstance> { base().into_iter().chain(tufts(still).into_iter().map(|t| t.2)).collect() };
    let one = look(Primary::Mesh { samples: 1 }, None);
    // In the band of rows of a tuft at `y` (its faces y..y+1, leaning), on its side.
    let band = |i: usize, y: f32, left: bool| {
        let row = (i as u32) / PIC.0;
        let col = (i as u32) % PIC.0;
        let top = ((top_y - (y + 1.4)) * ppv).max(0.0) as u32;
        let bottom = ((top_y - (y - 0.4)) * ppv) as u32;
        row >= top && row < bottom && ((col < PIC.0 / 2) == left)
    };
    let mut seen_windy = BTreeSet::new();
    let mut seen_still = BTreeSet::new();
    let mut bad = Vec::new();
    let mut cores = twins(&audit, &draw, &scene(with(false)), None);
    let mut still_cores = twins(&audit, &draw, &scene(with(true)), None);
    let mut empty = core(&audit, &draw, scene(base()), None, false);
    // No sun shadows: a tuft is seen by its own faces, not by a shadow it casts into the picture.
    for c in cores.iter_mut().chain(still_cores.iter_mut()).chain([&mut empty]) {
        c.set_fine_shadows(false);
    }
    let cases: Vec<Case> = tufts(true)
        .iter()
        .map(|(n, _, i)| match i.place {
            FinePlace::Meadow { pos, .. } => Case { name: Box::leak(n.clone().into_boxed_str()), class: Class::Cover, at: pos, want: Drawn },
            _ => unreachable!(),
        })
        .collect();
    for k in 0..8u32 {
        audit.rig.run_clock(k + 1);
        let seconds = f64::from(CLOCK) + 0.9 * f64::from(k);
        for c in cores.iter_mut().chain(still_cores.iter_mut()).chain([&mut empty]) {
            c.set_presentation_seconds(Some(seconds));
            c.set_meadow_clock(seconds);
        }
        let nothing = audit.rig.shot(&mut empty, &view, one);
        let on = audit.rig.shot(&mut cores[0], &view, one);
        let d_windy = drawn(&audit.rig, &cores[0]);
        let off = audit.rig.shot(&mut cores[1], &view, one);
        let still_on = audit.rig.shot(&mut still_cores[0], &view, one);
        let d_still = drawn(&audit.rig, &still_cores[0]);
        let still_off = audit.rig.shot(&mut still_cores[1], &view, one);
        for (what, a, b) in [("windy", &off, &on), ("still", &still_off, &still_on)] {
            if let Some(why) = difference(a, b) {
                bad.push(format!("picture {k}, {what} tufts: {why}"));
            }
        }
        let diff_w = changes(&nothing.rgba, &off.rgba, 4);
        let diff_s = changes(&nothing.rgba, &still_off.rgba, 4);
        eprintln!("picture {k}: the windy tufts change {} pixels, the still ones {}", diff_w.len(), diff_s.len());
        for (name, y, _) in tufts(false) {
            let left = name.starts_with("left");
            if diff_w.iter().any(|&i| band(i, y, left)) {
                seen_windy.insert(name.clone());
                if k > 0 && let Some(d) = &d_windy {
                    match d.drawn(&cases, &name) {
                        Some(true) => {}
                        got => bad.push(format!("picture {k}: {name} (windy) is seen in the cull-off picture but not drawn ({got:?})")),
                    }
                    if d.of(&cases, &name).iter().any(|l| !l.settled) {
                        bad.push(format!("fixture: picture {k}: {name} (windy) is not settled, so the cull gives it no box"));
                    }
                }
            }
            if diff_s.iter().any(|&i| band(i, y, left)) {
                seen_still.insert(name.clone());
            }
        }
        if k > 0 && let Some(d) = &d_still {
            for side in ["left", "right"] {
                let name = format!("{side} tuft 8 pixels out");
                if d.drawn(&cases, &name) != Some(false) {
                    bad.push(format!("picture {k}: {name} (still) must be listed and skipped: {:?}", d.drawn(&cases, &name)));
                }
            }
        }
    }
    eprintln!("seen windy: {seen_windy:?}; seen still: {seen_still:?}");
    let carried: Vec<_> = seen_windy.difference(&seen_still).collect();
    assert!(!carried.is_empty(), "fixture: no tuft was carried into the picture by the wind alone (windy {seen_windy:?}, still {seen_still:?})");
    assert!(bad.is_empty(), "the wind's tufts:\n{}", bad.join("\n"));
    audit.finish();
}

// --- 4. the ray primary ---------------------------------------------------------------------------

/// Requirement 4: the ray primary (no terrain test for cover there). Camera A then a slide of
/// five views: every picture is the cull-off one; on camera A, settled, the bricks off the
/// picture are skipped and every other brick (those behind the hill included) is drawn.
#[test]
fn on_the_ray_primary_only_bricks_off_the_picture_are_skipped() {
    let Some((audit, draw)) = world() else { return };
    let cases = cases();
    let mut cores = twins(&audit, &draw, &scene(instances(0.0)), None);
    let ray = look(Primary::Ray, None);
    let mut views: Vec<(String, CoreView)> = vec![("camera A".into(), camera_a()), ("camera A again".into(), camera_a())];
    for x in [19.4, 18.7, 21.3, 23.1, 20.0] {
        views.push((format!("slide to {x}"), parallel([x, 12.0, 18.0], false, 0.25)));
    }
    let mut bad = Vec::new();
    for (k, (label, view)) in views.iter().enumerate() {
        let on = audit.rig.shot(&mut cores[0], view, ray);
        let d = drawn(&audit.rig, &cores[0]);
        let off = audit.rig.shot(&mut cores[1], view, ray);
        if let Some(why) = difference(&off, &on) {
            bad.push(format!("picture {k} ({label}): {why}"));
        }
        if k == 1 {
            let d = d.expect("camera A: the camera's records were culled");
            assert!(d.remap.is_some(), "the entry cull ran on the ray primary");
            for c in cases.iter().filter(|c| c.class == Class::Cover && c.want == Behind) {
                assert!(d.of(&cases, c.name).iter().all(|l| l.settled), "fixture: {} is listed settled", c.name);
            }
            bad.extend(check(&cases, &d, |c| c.class == Class::Cover, |c| c.want != Off));
        }
    }
    assert!(bad.is_empty(), "the ray primary:\n{}", bad.join("\n"));
    audit.finish();
}

// --- 5. the kept-reference read ---------------------------------------------------------------------

/// Requirement 5, camera A at one sample and at four (the mesh path), settled: the bricks'
/// record (22 instances) draws exactly its shown bricks in its own order, through the cull's
/// list; the animal and building in the picture are drawn at their places, the ones behind the
/// hill (listed before them) are not; every drawn entry of layer A has a kept number below its
/// instance number (a skipped entry before it), so a vertex reading a reference by the wrong
/// number would draw another entry; and the picture and every pick equal the cull-off twin's
/// (which reads the copies itself). The copy references the vertex reads (`fineRefsOut`) have
/// no accessor: the picture is their oracle.
#[test]
fn the_entries_drawn_through_the_kept_list_are_the_right_ones() {
    let Some((audit, draw)) = world() else { return };
    let cases = cases();
    let mut bad = Vec::new();
    for samples in [1, 4] {
        let mut cores = twins(&audit, &draw, &scene(instances(0.0)), None);
        let mesh = look(Primary::Mesh { samples }, None);
        for k in 0..3 {
            let on = audit.rig.shot(&mut cores[0], &camera_a(), mesh);
            let d = drawn(&audit.rig, &cores[0]).expect("the camera's records were culled");
            let off = audit.rig.shot(&mut cores[1], &camera_a(), mesh);
            if let Some(why) = difference(&off, &on) {
                bad.push(format!("{samples} samples, picture {k}: {why}"));
            }
            if k == 0 {
                continue;
            }
            let remap = d.remap.as_ref().expect("the entry cull's list");
            let name = |i: u32| d.listed.iter().find(|l| l.instance == i).and_then(|l| d.case_of(&cases, l));
            // The bricks' record.
            let mut big = 0;
            for (src, out, kept) in &d.a_records {
                let run: Vec<u32> = (src[4]..src[4] + src[1]).collect();
                if !run.iter().any(|&i| name(i).is_some_and(|c| c.class == Class::Cover)) {
                    continue;
                }
                big += 1;
                assert!(run.len() > 16, "fixture: the bricks' record holds more than 16 instances ({})", run.len());
                let want: Vec<u32> = run.iter().copied().filter(|&i| name(i).is_some_and(|c| c.want == Drawn)).collect();
                if *kept != want {
                    bad.push(format!("{samples} samples, picture {k}: the bricks' record draws {kept:?}, want its shown bricks {want:?} (run {run:?})"));
                }
                if [out[0], out[2], out[3]] != [src[0], src[2], src[3]] {
                    bad.push(format!("{samples} samples, picture {k}: the bricks' record's faces changed: {src:?} to {out:?}"));
                }
            }
            assert!(big >= 1, "fixture: a record draws the bricks");
            // The figures and buildings.
            for l in d.listed.iter().filter(|l| l.class == Class::Sphere) {
                eprintln!("{samples} samples, picture {k}: {:?} at {:?}, sphere {:?}, kept {}", d.case_of(&cases, l).map(|c| c.name), l.at, l.sphere, d.kept.contains(&l.instance));
            }
            for c in cases.iter().filter(|c| c.class == Class::Sphere) {
                match (c.want, d.drawn(&cases, c.name)) {
                    (Drawn, Some(true)) | (Behind, Some(false)) | (Behind, None) => {}
                    (w, got) => bad.push(format!("{samples} samples, picture {k}: {} (want {w:?}): drawn {got:?}", c.name)),
                }
            }
            // Every drawn layer-A entry's kept number lies below its instance number.
            for (_, out, kept) in &d.a_records {
                for (j, &i) in kept.iter().enumerate() {
                    let number = out[4] + j as u32;
                    assert_eq!(remap[number as usize], i, "the list names the instance");
                    if number >= i && name(i).is_some() {
                        bad.push(format!("fixture: {} (instance {i}) keeps its own number {number}", name(i).unwrap().name));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "the kept-reference read:\n{}", bad.join("\n"));
    audit.finish();
}

// --- 6. past the list's room -----------------------------------------------------------------------

/// Requirement 6, run with `CUBARIUM_FINE_ENTRIES=40` (skipped otherwise). The list's room is
/// `max_entries()` (both the cull's lists are sized from it), and the camera's instances are
/// capped by the same number (the lister keeps the nearest), so a frame cannot list more rows
/// than the room through any public path. The nearest the test can come: the scene with 60
/// visible bricks more than the cap, so the list is full (rows equal to the room, the
/// boundary of `rows > room`). Over three pictures at one sample and Smooth's first three:
/// each equals the cull-off picture. Reports whether the cull ran at the boundary.
#[test]
fn a_full_list_draws_the_cull_off_picture() {
    if std::env::var("CUBARIUM_FINE_ENTRIES").ok().as_deref() != Some("40") {
        eprintln!("skipped: run with CUBARIUM_FINE_ENTRIES=40");
        return;
    }
    let Some((audit, draw)) = world() else { return };
    let room = super::super::super::fine::max_entries();
    assert_eq!(room, 40, "the cap read from the environment");
    let mut many = instances(0.0);
    for i in 0..60u64 {
        let at = [8.5 + (i % 12) as f32 * 2.0, [16.5f32, 18.5, 12.5, 14.5, 5.0][(i / 12) as usize], 2.5];
        many.push(FineInstance { key: 0x2F_0000 + i, model: BRICK, place: meadow(at, true) });
    }
    let mut bad = Vec::new();
    for (what, lk) in [("one sample", look(Primary::Mesh { samples: 1 }, None)), ("Smooth", smooth(1.0))] {
        let mut cores = twins(&audit, &draw, &scene(many.clone()), None);
        for k in 0..3 {
            let on = audit.rig.shot(&mut cores[0], &camera_a(), lk);
            let ran = cores[0].culled_remap().is_some();
            // The camera instances the culled records name (none: no record was culled).
            let rows = drawn(&audit.rig, &cores[0]).and_then(|d| d.listed.iter().map(|l| l.instance + 1).max());
            let off = audit.rig.shot(&mut cores[1], &camera_a(), lk);
            eprintln!("{what}, picture {k}: camera instances {rows:?} (room {room}), entry cull ran: {ran}");
            assert_eq!(rows, Some(room as u32), "fixture: {what}, picture {k}: the list is full (rows equal to the room)");
            if let Some(why) = difference(&off, &on) {
                bad.push(format!("{what}, picture {k}, a full list: {why}"));
            }
        }
    }
    assert!(bad.is_empty(), "past the room:\n{}", bad.join("\n"));
    audit.finish();
}

// --- 7. merged lists -----------------------------------------------------------------------------------

/// Requirement 7: the frame split into a static list (the bricks, plants, buildings) and a
/// dynamic one (the animals, moving a quarter voxel a picture), merged for the draw, the twins
/// split alike. Twelve pictures sliding camera A under Smooth and at one sample: each equals
/// the cull-off picture, the frame must be merged (the dynamic list holds copies), and the cull
/// must have skipped cover on some picture.
#[test]
fn cover_in_a_merged_frame_draws_the_cull_off_picture() {
    let Some((mut audit, draw)) = world() else { return };
    let views: Vec<(String, CoreView)> = (0..12)
        .map(|k| {
            let x = 20.0 + 0.37 * (k as f32 - 6.0);
            (format!("slide to {x:.2}"), parallel([x, 12.0, 18.0], false, 0.25))
        })
        .collect();
    let moving = |k: usize| instances(0.25 * k as f32);
    let mut failures = Vec::new();
    for (what, lk) in [("Smooth", smooth(1.0)), ("one sample", look(Primary::Mesh { samples: 1 }, None))] {
        let mut cores = twins(&audit, &draw, &scene(instances(0.0)), None);
        for c in cores.iter_mut() {
            c.fine.as_mut().unwrap().set_split(true);
        }
        let (bad, skips, _) = run_sequence(&mut audit, &mut cores, &views, lk, Some(&moving), None);
        failures.extend(bad.into_iter().map(|b| format!("{what}: {b}")));
        assert!(cores[0].fine.as_ref().unwrap().dynamic_copies().is_some(), "fixture: the frame is split");
        let skipped = skips.iter().filter(|s| s.as_ref().is_some_and(|s| !s.is_empty())).count();
        eprintln!("{what}: cover skipped on {skipped} of {} merged pictures: {skips:?}", views.len());
        assert!(skipped > 0, "fixture: {what}: the cull skipped no cover in a merged frame");
    }
    assert!(failures.is_empty(), "merged lists:\n{}", failures.join("\n"));
    audit.finish();
}
