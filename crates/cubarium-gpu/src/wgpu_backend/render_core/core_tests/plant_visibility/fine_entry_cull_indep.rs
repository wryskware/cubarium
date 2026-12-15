//! HIDDEN-CULL-TESTS (the independent pass on "the card skips every fine model it can tell is
//! hidden"): the law is that **the picture and the picks are the same with the cull on and off**
//! for every camera; what can show is drawn; what cannot is really skipped; nothing else (sun
//! shadows) depended on the skipped draws.
//!
//! Oracles, none taken from today's output:
//! - The picture and the surface (what a click names) of the same frame with the fine cull off
//!   (`set_cull_fine_plants(false)`, the draw of every listed record), or, for a core's first
//!   picture, of a twin core made the same way with the cull off.
//! - Hand-worked placement against one parallel camera ("camera A", below): which entries can
//!   show and which cannot, from the picture's edges, its two-pixel margin and the terrain.
//! - What is drawn is read back from what the draw calls consume: the records the camera draws
//!   with after the cull (`culled_plant_args`, `culled_cover_args`) and, with the entry cull,
//!   the list its vertex reads each instance through (`culled_remap`); each instance is named by
//!   its own world place, decoded from the copies and the arena the vertex reads
//!   (`rcore_fine.wgsl`'s `fineCameraEntry`), never by an assumed numbering.
//!
//! A child of `plant_visibility` (its audit fixture, whose plant feed gives the cull its terrain
//! tiles); GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::fine_skin::{MeshVoxel, model_from_voxels_in};
use crate::frig::IDENTITY;
use crate::wgpu_backend::render_core::fine::PlantMorph;
use super::super::temporal::SETTINGS;
use crate::wgpu_backend::render_core::temporal::Settings;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, SunPath, meadow::GroundPaint};
use std::collections::BTreeSet;

// --- the world --------------------------------------------------------------------------------
//
// Camera A: parallel, looking along +z from z -2, a quarter voxel a pixel: the picture is x
// 8..32 and y 4..20 (96 x 64 pixels); its 8x8 tiles are 2 x 2 voxels; the two-pixel margin is
// half a voxel. The ring is 40 voxels round x (z does not wrap in this rig).
//
// The terrain: a floor (y 0..2) and a ridge at z 5..7 across the whole ring, its crest at y 16,
// with a notch at x 27..30 down to y 6. Camera A sees the ridge's face in every tile of rows
// y 4..16 and columns x 8..26 (the column 26..28 holds the notch), so a box whose rectangle,
// rounded out by the margin, lies in x 8.5..25.5, y 4.5..15.5 and behind z 7 is behind the
// terrain in every tile it touches.

const RING: f32 = W as f32;

fn camera_a() -> CoreView {
    parallel([20.0, 12.0, 18.0], false, 0.25)
}

fn terrain() -> Scene {
    let mut s = Scene::empty();
    for x in 0..W {
        for z in 0..D {
            s.solid(x, 0, z, 1);
            s.solid(x, 1, z, 3);
        }
        let top = if (27..30).contains(&x) { 6 } else { 16 };
        for y in 2..top {
            for z in 5..7 {
                s.solid(x, y, z, 2);
            }
        }
    }
    s
}

/// A tree at quarter voxels: a trunk 0.5 x `trunk / 4` x 0.5 and a crown 1.5 x 1 x 1.5 over it.
/// Its crown's x runs from `root + 0.5 + anchor_x` for 1.5 (anchor -0.75: centred on the root
/// cell's middle); z from `root - 0.25` to `root + 1.25`.
fn tree(name: &str, trunk: i32, anchor_x: f32, rgb: [f32; 3], emit: Option<[f32; 3]>) -> Model {
    let mut cells = Vec::new();
    for y in 0..trunk {
        for x in 2..4 {
            for z in 2..4 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in trunk..trunk + 4 {
        for x in 0..6 {
            for z in 0..6 {
                cells.push(([x, y, z], 1u16, 0u8));
            }
        }
    }
    let mut m = Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [anchor_x, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: rgb, emit }],
    )
    .unwrap();
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

/// A cover brick: one voxel wide and one tall, a quarter deep (quarter voxels).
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
    model_from_voxels_in("indep animal", &voxels, 0.25, 1, None).unwrap()
}

/// A building: a plain block a voxel a side.
fn house() -> Model {
    let cells = (0..4).flat_map(|x| (0..4).flat_map(move |y| (0..4).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "indep house".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.6, 0.6, 0.7], emit: None }],
    )
    .unwrap()
}

// Models (their index in the scene).
const TREE: usize = 0;
const TREE_SHIFT: usize = 1;
const TREE_TALL: usize = 2;
const TREE_SHADOW: usize = 3;
const TREE_GLOW: usize = 4;
const BRICK: usize = 5;
const TUFT_WIND: usize = 6;
const ANIMAL: usize = 7;
const HOUSE: usize = 8;

fn models() -> Vec<Model> {
    vec![
        tree("indep tree", 4, -0.75, [0.2, 0.75, 0.3], None),
        // Crown from root + 0.25 (its box from root + 0.25 - 1/32).
        tree("indep tree shifted", 4, -0.25, [0.3, 0.7, 0.2], None),
        // Trunk 6 voxels: from a root at y 10 its crown is y 16..17, over the crest.
        tree("indep tall tree", 24, -0.75, [0.25, 0.65, 0.35], None),
        // Trunk 8 voxels: a crown at y 16..17 from a root at y 8, to cast onto the ridge.
        tree("indep shadow tree", 32, -0.75, [0.2, 0.6, 0.2], None),
        tree("indep glow tree", 4, -0.75, [0.9, 0.8, 0.3], Some([4.0, 3.0, 1.0])),
        brick("indep brick", 4, [0.8, 0.8, 0.1]),
        brick("indep wind tuft", 2, [0.9, 0.3, 0.6]),
        animal(),
        house(),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    /// A grown plant (the plant pass's records): named by its arena entry.
    Plant,
    /// A settled cover brick in layer A: named by its copy.
    Cover,
    /// An ordinary layer-A entry (an animal, a building): named by its arena entry.
    Sphere,
}

/// What camera A must do with an entry.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    Drawn,
    Skipped,
    Any,
}
use Expect::{Any, Drawn, Skipped};

struct Case {
    name: &'static str,
    class: Class,
    /// Its place (a plant's root, a brick's or animal's position).
    at: [f32; 3],
    expect: Expect,
    /// In the record of more than 16 bricks.
    big: bool,
}

/// A grown plant: its slot in the plant feed, model, root, top (voxels over the root) and tip.
struct Grown {
    name: &'static str,
    model: usize,
    root: [u32; 3],
    top: f32,
    tip: f32,
    expect: Expect,
}

/// The grown plants, hand-worked against camera A (crowns 1.5 wide, boxes 1/32 past them).
fn plants() -> Vec<Grown> {
    let g = |name, model, root, top, tip, expect| Grown { name, model, root, top, tip, expect };
    vec![
        g("plant in the picture", TREE, [16, 8, 1], 2.0, 0.0, Drawn),
        // Box x 10.72..12.28, y 7.97..10.03: wholly behind the ridge.
        g("plant behind the ridge", TREE, [11, 8, 16], 2.0, 0.0, Skipped),
        // Crown x 27.75..29.25, y 6..7, seen through the notch (its floor at y 6).
        g("plant half behind the ridge", TREE, [28, 5, 16], 2.0, 0.0, Drawn),
        // Behind the ridge, its crown (y 16..17) over the crest.
        g("plant taller than the ridge", TREE_TALL, [13, 10, 16], 7.0, 0.0, Drawn),
        // At rest its box ends at x 7.28 (3 pixels off the left edge); its tip carries the
        // crown 4 voxels toward +x, into the picture.
        g("plant swayed into the picture", TREE, [6, 8, 1], 2.0, 4.0, Drawn),
        // Box from x 32.22: off the right edge by 0.9 pixels, inside the margin.
        g("plant inside the margin", TREE_SHIFT, [32, 8, 1], 2.0, 0.0, Drawn),
        // Box from x 34.22: 9 pixels off the right edge.
        g("plant off the right edge", TREE_SHIFT, [34, 12, 1], 2.0, 0.0, Skipped),
        // Box to x 5.28 (and from 43.72 on the next lap): off the left edge.
        g("plant off the left edge", TREE, [4, 12, 1], 2.0, 0.0, Skipped),
        // Box from y 20.97: off the top edge.
        g("plant off the top edge", TREE, [20, 21, 1], 2.0, 0.0, Skipped),
        // Box to y 2.03: off the bottom edge.
        g("plant off the bottom edge", TREE, [24, 0, 1], 2.0, 0.0, Skipped),
        // Box from x 34.72; its shadow falls on the ridge's face in the picture (requirement 6).
        g("tall plant off the picture, casting into it", TREE_SHADOW, [35, 8, 0], 9.0, 0.0, Skipped),
        // Box to x 7.28: 2.9 pixels off the left edge; it glows.
        g("glowing plant off the picture", TREE_GLOW, [6, 14, 1], 2.0, 0.0, Skipped),
        // Sways toward -x; there for the other cameras.
        g("plant swaying toward -x", TREE, [30, 12, 10], 2.0, -3.0, Any),
    ]
}

/// Every layer-A entry, in the scene's order (after the grown plants).
fn others() -> Vec<(Case, FineInstance)> {
    let mut out = Vec::new();
    let mut key = 0x1D_0000u64;
    let mut push = |name, class, model, at: [f32; 3], expect, big, place: FinePlace| {
        key += 1;
        out.push((Case { name, class, at, expect, big }, FineInstance { key, model, place }));
        let _ = model;
    };
    let meadow = |at: [f32; 3], still| FinePlace::Meadow { pos: at, layered: true, still };
    // The record of more than 16 bricks (one model): shown, hidden and off the picture, mixed.
    // A brick's box reaches about 0.4 past its sides (its foot's pad), none above its top.
    let shown = [[10.0, 12.0, 1.0], [13.0, 12.0, 1.0], [16.0, 12.0, 1.0], [19.0, 12.0, 1.0], [22.0, 12.0, 1.0], [25.0, 12.0, 1.0],
        [11.5, 15.0, 1.0], [17.5, 15.0, 1.0], [23.5, 15.0, 1.0]];
    let hidden = [[9.5, 8.0, 18.0], [12.5, 8.0, 18.0], [15.5, 8.0, 18.0], [18.5, 8.0, 18.0], [21.5, 8.0, 18.0],
        [11.0, 8.0, 22.0], [14.0, 8.0, 22.0], [17.0, 8.0, 22.0], [10.5, 12.0, 20.0], [13.5, 12.0, 20.0], [16.5, 12.0, 20.0]];
    let off: [([f32; 3], &str); 6] = [
        ([35.0, 8.0, 1.0], "brick off the right edge"),
        ([5.0, 8.0, 1.0], "brick off the left edge"),
        ([20.0, 23.0, 1.0], "brick off the top edge"),
        ([20.0, 1.5, 1.0], "brick off the bottom edge"),
        ([34.0, 16.0, 1.0], "second brick off the right edge"),
        ([26.0, 1.5, 1.0], "second brick off the bottom edge"),
    ];
    let (mut s, mut h, mut o) = (shown.iter(), hidden.iter(), off.iter());
    loop {
        let mut any = false;
        if let Some(&at) = s.next() {
            push("brick in the picture", Class::Cover, BRICK, at, Drawn, true, meadow(at, true));
            any = true;
        }
        if let Some(&at) = h.next() {
            push("brick behind the ridge", Class::Cover, BRICK, at, Skipped, true, meadow(at, true));
            any = true;
        }
        if let Some(&(at, name)) = o.next() {
            push(name, Class::Cover, BRICK, at, Skipped, true, meadow(at, true));
            any = true;
        }
        if !any {
            break;
        }
    }
    // A tuft that leans in the wind, its rest faces 2 pixels left of the picture.
    let at = [7.0, 16.0, 1.0];
    push("tuft leaning into the picture", Class::Cover, TUFT_WIND, at, Drawn, false, meadow(at, false));
    let posed = |at: [f32; 3]| FinePlace::Posed { pos: at, heading: 0.0, first: 0, count: 1 };
    let building = |at: [f32; 3]| FinePlace::Building { pos: at, heading: 0.0 };
    push("animal in the picture", Class::Sphere, ANIMAL, [20.0, 8.0, 1.0], Drawn, false, posed([20.0, 8.0, 1.0]));
    // Its sphere box (the lister's sphere, up to 4.9 voxels round its middle) x 10.1..19.9,
    // y 5.1..14.9, behind the ridge.
    push("animal behind the ridge", Class::Sphere, ANIMAL, [14.5, 9.5, 18.0], Skipped, false, posed([14.5, 9.5, 18.0]));
    // Its middle on the ring's seam: off both edges on both laps.
    push("animal off the picture", Class::Sphere, ANIMAL, [39.5, 8.0, 1.0], Skipped, false, posed([39.5, 8.0, 1.0]));
    push("building in the picture", Class::Sphere, HOUSE, [24.0, 8.0, 1.0], Drawn, false, building([24.0, 8.0, 1.0]));
    push("building behind the ridge", Class::Sphere, HOUSE, [19.5, 9.5, 21.0], Skipped, false, building([19.5, 9.5, 21.0]));
    push("building off the picture", Class::Sphere, HOUSE, [39.5, 14.0, 1.0], Skipped, false, building([39.5, 14.0, 1.0]));
    out
}

/// The whole scene's cases (grown plants first) and instances.
fn scene_parts() -> (Vec<Case>, Vec<FineInstance>) {
    let mut cases = Vec::new();
    let mut instances = Vec::new();
    for (slot, g) in plants().into_iter().enumerate() {
        let root = g.root.map(|v| v as f32);
        cases.push(Case { name: g.name, class: Class::Plant, at: root, expect: g.expect, big: false });
        instances.push(FineInstance {
            key: 0x1C_0000 + slot as u64,
            model: g.model,
            place: FinePlace::Grown {
                root, quarter: 0, plant: Some(slot as u32), exponent: 1.0, top: g.top,
                morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) },
            },
        });
    }
    for (case, inst) in others() {
        cases.push(case);
        instances.push(inst);
    }
    // Fixture: same-class places far enough apart to name each instance (round the ring).
    for (i, a) in cases.iter().enumerate() {
        for b in &cases[i + 1..] {
            if a.class == b.class {
                assert!(wrapped(a.at, b.at) > 2.5, "fixture: {} and {} too close to tell apart", a.name, b.name);
            }
        }
    }
    (cases, instances)
}

fn scene(instances: Vec<FineInstance>) -> FineScene {
    FineScene { models: models(), instances, level: Some(0), ..Default::default() }
}

/// Distance round the ring (x wraps).
fn wrapped(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = (a[0] - b[0]).rem_euclid(RING);
    let dx = dx.min(RING - dx);
    (dx * dx + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The audit fixture with the terrain, the plant feed (a stand at each grown plant's root, with
/// its tip, and the coarse cells under the picture the cull's tiles take), the meadow's paint
/// and `instances`. `None` (skipped) without a device or indirect first instances.
fn world(instances: Vec<FineInstance>) -> Option<(Audit, LifeDraw, Scene)> {
    let mut audit = Audit::new()?;
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return None;
    }
    let mut feed: Vec<Plant> = plants().iter().map(|g| stand(wood(g.root), g.tip)).collect();
    feed.push(Plant { cells: (0..PIC.0.div_ceil(8)).flat_map(|x| (0..PIC.1.div_ceil(8)).map(move |z| wood([x, 0, z]))).collect(), tip: 0.0 });
    let draw = audit.publish(&feed);
    let ground = terrain();
    audit.rig.load(&ground);
    dress(&mut audit.core, &audit.rig, &ground, scene(instances));
    Some((audit, draw, ground))
}

/// A core's terrain, meadow and fine models (shadows on), as `world` gives the audit's.
fn dress(core: &mut RenderCore, rig: &Rig, ground: &Scene, fine: FineScene) {
    let gpu = &rig.gpu;
    core.rebuild_bricks(gpu).unwrap();
    core.sync_meshes(gpu, &rig.r, &ground.cells).unwrap();
    core.set_meadow(gpu, &[GroundPaint { site: [20, 1, 2], rgba: 0xff33_8833 }], None, true).unwrap();
    core.set_fine(gpu, &rig.r, Some(fine)).unwrap();
    core.set_fine_poses(vec![IDENTITY]);
    core.set_fine_shadows(true);
}

/// A fresh core over the audit's rig, dressed as the audit's (its plant feed `draw`).
fn twin(audit: &Audit, draw: &LifeDraw, ground: &Scene, fine: FineScene) -> RenderCore {
    let mut core = audit.rig.core();
    core.set_presentation_seconds(Some(f64::from(CLOCK)));
    core.set_life_draw(Some(draw.clone()));
    dress(&mut core, &audit.rig, ground, fine);
    core
}

/// The four-sample mesh (the cover's wind is known only there) with the marched sun, the app's
/// (the fine models cast into it).
fn four() -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 4 }, sun: SunPath::March, life: true, water: false, haze: false, ..plain() }
}

fn shot(rig: &Rig, core: &mut RenderCore, view: &CoreView, cull: bool, look: CoreLook) -> Shot {
    core.reset_history();
    core.set_cull_fine_plants(cull);
    rig.shot(core, view, look)
}

/// The picture and the surface (every pixel's pick) the same; else what differs.
fn difference(off: &Shot, on: &Shot) -> Option<String> {
    let rgba = changes(&off.rgba, &on.rgba, 4);
    let picks: Vec<usize> = off.surface.iter().zip(&on.surface).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(i)).collect();
    if rgba.is_empty() && picks.is_empty() {
        return None;
    }
    let at = |i: usize| (i as u32 % PIC.0, i as u32 / PIC.0);
    Some(format!(
        "{} colour pixels and {} picks differ (first colour {:?}, first pick {:?}: off {:?}, on {:?})",
        rgba.len(), picks.len(), rgba.first().map(|&i| at(i)), picks.first().map(|&i| at(i)),
        picks.first().map(|&i| off.surface[i]), picks.first().map(|&i| on.surface[i]),
    ))
}

// --- what the last picture's camera records drew -----------------------------------------------

/// One indirect record: indices, instances, first index, base vertex, first instance.
type Record = [u32; 5];

struct Reading {
    /// Every camera instance a culled record names before the cull: its class and place.
    listed: Vec<(u32, Class, [f32; 3])>,
    /// The instances the records draw after it (through the cull's list where it ran).
    kept: BTreeSet<u32>,
    /// Layer A's records before and after the cull, and what each draws after it, in order.
    a_records: Vec<(Record, Record, Vec<u32>)>,
    /// Whether the draws read the kept instances through the entry cull's list.
    remapped: bool,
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
    let through = |a: &Record| -> Vec<u32> {
        (a[4]..a[4] + a[1]).map(|i| remap.as_ref().map_or(i, |l| l[i as usize])).collect()
    };
    let kept: BTreeSet<u32> = p_out.iter().chain(&a_out).flat_map(|a| through(a)).collect();
    let a_records = a_src.iter().zip(&a_out).map(|(s, o)| (*s, *o, through(o))).collect();

    // Each listed instance's place: its copy reference (`fineCopies[2 + i]`), then the arena
    // entry (a plant, an ordinary entry) or the cover copy it names.
    let runs = |rs: &[Record]| rs.iter().flat_map(|a| a[4]..a[4] + a[1]).collect::<BTreeSet<u32>>();
    let (p_inst, a_inst) = (runs(&p_src), runs(&a_src));
    let last = p_inst.iter().chain(&a_inst).max().copied()?;
    let [arena, copies, _] = fine.written_buffers();
    let head = read_words(gpu, copies, 16 * (u64::from(last) + 3)).unwrap();
    let reference = |i: u32| -> [u32; 4] { std::array::from_fn(|k| head[4 * (2 + i as usize) + k]) };
    let params_w = head[7];
    let mut named: Vec<(u32, Class, u32)> = p_inst.iter().map(|&i| (i, Class::Plant, reference(i)[0])).collect();
    for &i in &a_inst {
        let r = reference(i);
        if r[1] == u32::MAX {
            named.push((i, Class::Sphere, r[0]));
        } else if r[1] & 0x8000_0000 == 0 {
            named.push((i, Class::Cover, r[0]));
        }
    }
    let rows = named.iter().filter(|n| n.1 != Class::Cover).map(|n| n.2).max();
    let arena_words = rows.map(|r| read_words(gpu, arena, 16 * (4096 + 20 * (u64::from(r) + 1))).unwrap());
    let cover_end = named.iter().filter(|n| n.1 == Class::Cover).map(|n| params_w + 3 * n.2 + 3).max();
    let cover_words = cover_end.map(|n| read_words(gpu, copies, 16 * u64::from(n)).unwrap());
    let listed = named
        .into_iter()
        .map(|(i, class, row)| {
            let at = if class == Class::Cover {
                let w = cover_words.as_ref().unwrap();
                let at = 4 * (params_w + 3 * row) as usize;
                let r = reference(i);
                [f(w[at]) + f(r[2]), f(w[at + 1]), f(w[at + 2]) + f(r[3])]
            } else {
                let w = arena_words.as_ref().unwrap();
                let at = 4 * (4096 + 20 * row) as usize;
                [f(w[at]), f(w[at + 1]), f(w[at + 2])]
            };
            (i, class, at)
        })
        .collect();
    Some(Reading { listed, kept, a_records, remapped: remap.is_some() })
}

impl Reading {
    /// The listed instances of `case` (by class and nearest place round the ring).
    fn of(&self, cases: &[Case], case: &Case) -> Vec<u32> {
        self.listed
            .iter()
            .filter(|(_, class, at)| {
                *class == case.class
                    && cases.iter().filter(|c| c.class == *class).min_by(|a, b| wrapped(a.at, *at).total_cmp(&wrapped(b.at, *at))).is_some_and(|c| std::ptr::eq(c, case))
                    && wrapped(case.at, *at) < 1.25
            })
            .map(|l| l.0)
            .collect()
    }

    /// Whether any listed copy of `case` is drawn (`None`: none is listed).
    fn drawn(&self, cases: &[Case], case: &Case) -> Option<bool> {
        let ids = self.of(cases, case);
        (!ids.is_empty()).then(|| ids.iter().any(|i| self.kept.contains(i)))
    }

    fn skipped_count(&self) -> usize {
        self.listed.iter().filter(|l| !self.kept.contains(&l.0)).count()
    }
}

/// Camera A, cull off then on (the off frame settles the cover first): both pictures and what
/// the on frame's records drew.
fn camera_a_pair(audit: &mut Audit) -> (Shot, Shot, Reading) {
    let view = camera_a();
    let off = shot(&audit.rig, &mut audit.core, &view, false, four());
    let on = shot(&audit.rig, &mut audit.core, &view, true, four());
    let d = drawn(&audit.rig, &audit.core).expect("camera A: the camera's records were culled");
    (off, on, d)
}

/// Each case of `pick` against camera A's verdicts: `want` its expectation; unlisted counts as
/// not drawn (the lister left it out). Returns the failures.
fn check(cases: &[Case], d: &Reading, pick: impl Fn(&Case) -> bool) -> Vec<String> {
    let mut bad = Vec::new();
    for case in cases.iter().filter(|c| pick(c)) {
        let got = d.drawn(cases, case);
        match (case.expect, got) {
            (Drawn, Some(true)) | (Skipped, Some(false)) | (Skipped, None) | (Any, _) => {}
            (Drawn, None) => bad.push(format!("{} at {:?}: not even listed (fixture)", case.name, case.at)),
            (want, Some(drew)) => bad.push(format!("{} at {:?}: want {want:?}, the records {}", case.name, case.at,
                if drew { "draw it" } else { "skip it" })),
        }
    }
    bad
}

// --- 1. the same picture and picks for every camera ------------------------------------------

/// A seeded walk of cameras (positions, turns, zooms, both projections): `n` views.
fn walk(seed: u64, n: usize) -> Vec<(String, CoreView)> {
    let mut s = seed;
    let mut u = || {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    let (mut focus, mut yaw, mut pitch, mut zoom) = ([20.0f32, 8.0, 10.0], 0.0f32, 20.0f32, 20.0f32);
    (0..n)
        .map(|i| {
            focus[0] += (u() - 0.5) * 12.0;
            focus[1] = (focus[1] + (u() - 0.5) * 6.0).clamp(0.0, 22.0);
            focus[2] = (focus[2] + (u() - 0.5) * 10.0).clamp(-6.0, 30.0);
            yaw += (u() - 0.5) * 120.0;
            pitch = (pitch + (u() - 0.5) * 50.0).clamp(-20.0, 88.0);
            zoom = (zoom * 2f32.powf((u() - 0.5) * 2.5)).clamp(1.0, 60.0);
            let label = format!("walk {i} (focus {focus:?}, yaw {yaw:.1}, pitch {pitch:.1}, zoom {zoom:.2})");
            let view = if u() < 0.75 {
                perspective(focus, yaw, pitch, zoom)
            } else {
                CoreCamera::orthographic(focus, yaw, pitch, zoom.max(2.0)).view(PIC)
            };
            (label, view)
        })
        .collect()
}

/// A parallel view along +z: the picture's middle at `mid` (x, y), its near plane (the rays'
/// start) at z `near`, its far plane `reach` past it, `vpp` voxels a pixel.
fn slab(mid: [f32; 2], near: f32, vpp: f32, reach: f32) -> CoreView {
    let origin = [mid[0] - vpp * PIC.0 as f32 / 2.0, mid[1] + vpp * PIC.1 as f32 / 2.0, near];
    CoreView::parallel(
        RayMap { origin, origin_x: [vpp, 0.0, 0.0], origin_y: [0.0, -vpp, 0.0], dir: [0.0, 0.0, 1.0], dir_x: [0.0; 3], dir_y: [0.0; 3], reach },
        None,
        PIC,
    )
}

/// Requirement 1. The scene holds every kind (grown plants that sway, a record of 26 settled
/// bricks, a wind tuft, animals, buildings) on a floor with a ridge. Cameras: a seeded walk of
/// 28; an entry of each kind straddling each of the four edges (a parallel camera whose edge
/// runs through its middle); the near plane and the far plane cutting through an animal and a
/// plant; the eye inside a plant's crown and inside an animal's box; and Smooth's jitter (three
/// frames each arm after a reset, frame k against frame k). Every picture and every pick with
/// the cull on is the one with it off. The cull must have run on most cameras and skipped
/// something, else the walk did not test it.
#[test]
fn every_camera_draws_the_cull_off_picture_and_picks() {
    const SEED: u64 = 0x5EED_C011;
    let (_, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let mut views: Vec<(String, CoreView)> = vec![("camera A".into(), camera_a())];
    // Middles: the animal (20.5, 8.5), the building (24.5, 8.5), the plant's crown
    // (16.5, 9.5), a brick (13.5, 12.5); the picture is 12 x 8 voxels at an eighth.
    for (what, [x, y]) in [("animal", [20.5, 8.5]), ("building", [24.5, 8.5]), ("plant", [16.5, 9.5]), ("brick", [13.5, 12.5])] {
        for (edge, mid) in [("left", [x + 6.0, y]), ("right", [x - 6.0, y]), ("top", [x, y - 4.0]), ("bottom", [x, y + 4.0])] {
            views.push((format!("the {what} on the {edge} edge"), parallel([mid[0], mid[1], 18.0], false, 0.125)));
        }
    }
    views.push(("the near plane through the animal".into(), slab([20.5, 8.5], 1.5, 0.125, 80.0)));
    views.push(("the near plane through a brick".into(), slab([13.5, 12.5], 1.1, 0.125, 80.0)));
    views.push(("the far plane through the animal".into(), slab([20.5, 8.5], -2.0, 0.125, 3.5)));
    views.push(("the far plane through the plant's crown".into(), slab([16.5, 9.5], -2.0, 0.125, 3.5)));
    views.push(("the eye in the plant's crown".into(), perspective([16.5, 9.5, 1.5], 30.0, 10.0, 0.3)));
    views.push(("the eye in the animal's box".into(), perspective([20.5, 8.5, 1.5], 200.0, 5.0, 2.0)));
    views.extend(walk(SEED, 28));
    // The grown plants cast into the fine sun map too: the skipped ones' shadows must stay.
    audit.core.set_fine_shadow_plants(true);

    let mut failures = Vec::new();
    let (mut ran, mut skipped) = (0, 0);
    for (label, view) in &views {
        let off = shot(&audit.rig, &mut audit.core, view, false, four());
        let on = shot(&audit.rig, &mut audit.core, view, true, four());
        if let Some(d) = drawn(&audit.rig, &audit.core).filter(|d| d.remapped) {
            ran += 1;
            skipped += d.skipped_count();
        }
        if let Some(why) = difference(&off, &on) {
            failures.push(format!("{label}: {why}"));
        }
    }
    // Smooth: the temporal resolve's jitter, frame k of each arm from a reset.
    let smooth = CoreLook { primary: Primary::Mesh { samples: 1 }, temporal: Some(Settings { render_ratio: 1.0, ..SETTINGS }), ..four() };
    for (label, view) in [views[0].clone(), views[views.len() - 3].clone()] {
        let mut arms = [Vec::new(), Vec::new()];
        for (arm, cull) in [(0, false), (1, true)] {
            audit.core.reset_history();
            audit.core.set_cull_fine_plants(cull);
            for _ in 0..3 {
                arms[arm].push(audit.rig.shot(&mut audit.core, &view, smooth));
            }
        }
        for k in 0..3 {
            if let Some(why) = difference(&arms[0][k], &arms[1][k]) {
                failures.push(format!("Smooth frame {k}, {label}: {why}"));
            }
        }
    }
    eprintln!("entry cull ran on {ran} of {} cameras and skipped {skipped} instances (seed {SEED:#x})", views.len());
    assert!(failures.is_empty(), "the cull changed the picture (walk seed {SEED:#x}):\n{}", failures.join("\n"));
    assert!(ran * 2 >= views.len(), "the entry cull ran on only {ran} of {} cameras: the test did not test it", views.len());
    assert!(skipped > 0, "the cull skipped nothing on any camera: the test did not test it");
    audit.finish();
}

// --- 2. what can show is drawn ------------------------------------------------------------------

/// Requirement 2, by hand-worked placement against camera A: a plant half behind the ridge
/// (through its notch); a plant behind it but taller (its crown over the crest); a plant whose
/// rest box is 3 pixels off the left edge but whose tip carries its crown into the picture; a
/// plant whose box is off the right edge by 0.9 pixels (inside the two-pixel margin); a wind
/// tuft whose rest faces are 2 pixels off the left edge. Each is drawn, and the picture is the
/// cull-off one. Preconditions from the cull-off picture: the first three are seen (picked), the
/// margin plant is not (its box really is outside).
#[test]
fn what_can_show_is_drawn() {
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let (off, on, d) = camera_a_pair(&mut audit);
    let picked = |slot: usize| off.surface.iter().any(|&s| crate::wgpu_backend::life_feed::plant_pick_slot(s) == Some(slot as u32));
    for (slot, g) in plants().iter().enumerate() {
        match g.name {
            "plant half behind the ridge" | "plant taller than the ridge" | "plant swayed into the picture" =>
                assert!(picked(slot), "fixture: {} is seen in the cull-off picture", g.name),
            "plant inside the margin" => assert!(!picked(slot), "fixture: {} is outside the picture", g.name),
            _ => {}
        }
    }
    if let Some(why) = difference(&off, &on) {
        panic!("camera A: {why}");
    }
    let shows = ["plant in the picture", "plant half behind the ridge", "plant taller than the ridge", "plant swayed into the picture",
        "plant inside the margin", "tuft leaning into the picture", "animal in the picture", "building in the picture"];
    let bad = check(&cases, &d, |c| shows.contains(&c.name));
    assert!(bad.is_empty(), "what can show must be drawn:\n{}", bad.join("\n"));
    audit.finish();
}

// --- 3. what cannot show is skipped --------------------------------------------------------------

/// Requirement 3, against camera A: for each kind, entries wholly off the picture (plants and
/// bricks off each of the four edges; an animal and a building whose sphere box is off both
/// edges round the ring) and wholly behind the ridge are not drawn. Evidence: the records the
/// camera draws with after the cull, read through the cull's list (exactly what the draw calls
/// take; each instance named by its own place). Every skipped entry but the animal and building
/// off the picture must be listed (else the lister, not the card, left it out and the test
/// would not test the card).
#[test]
fn what_cannot_show_is_skipped_for_each_kind() {
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let (off, on, d) = camera_a_pair(&mut audit);
    if let Some(why) = difference(&off, &on) {
        panic!("camera A: {why}");
    }
    let mut bad = check(&cases, &d, |c| c.expect == Skipped);
    // Every skip must be the card's: all but the animal and building off the picture (whose
    // sphere box is the lister's own sphere, so the lister leaves them out first) are listed.
    for case in cases.iter().filter(|c| c.expect == Skipped && !(c.class == Class::Sphere && c.name.ends_with("off the picture"))) {
        if d.of(&cases, case).is_empty() {
            bad.push(format!("fixture: {} at {:?} is not listed, so the card never tested it", case.name, case.at));
        }
    }
    let unlisted: Vec<_> = cases.iter().filter(|c| c.expect == Skipped && d.of(&cases, c).is_empty()).map(|c| c.name).collect();
    eprintln!("left out by the lister (not drawn, not the card's test): {unlisted:?}");
    assert!(bad.is_empty(), "what cannot show must be skipped:\n{}", bad.join("\n"));
    assert!(d.remapped, "the entry cull ran (its list was read)");
    audit.finish();
}

// --- 4. each entry by itself inside a big record ----------------------------------------------

/// Requirement 4: the record of 26 bricks of one model (9 shown, 11 behind the ridge, 6 off the
/// picture, mixed in the scene's order) draws exactly the shown ones, in the record's order: for
/// every layer-A record over those bricks, what it draws after the cull is its own run with the
/// hidden and off-picture bricks taken out, nothing else changed in it (faces, base vertex).
#[test]
fn a_big_record_draws_exactly_its_shown_entries_in_order() {
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let (off, on, d) = camera_a_pair(&mut audit);
    if let Some(why) = difference(&off, &on) {
        panic!("camera A: {why}");
    }
    let case_of = |i: u32| -> Option<&Case> {
        let (_, class, at) = d.listed.iter().find(|l| l.0 == i)?;
        cases.iter().filter(|c| c.class == *class).min_by(|a, b| wrapped(a.at, *at).total_cmp(&wrapped(b.at, *at))).filter(|c| wrapped(c.at, *at) < 1.25)
    };
    let mut big_runs = 0;
    for (src, out, kept) in &d.a_records {
        let run: Vec<u32> = (src[4]..src[4] + src[1]).collect();
        if !run.iter().any(|&i| case_of(i).is_some_and(|c| c.big)) {
            continue;
        }
        big_runs += 1;
        assert!(run.len() > 16, "fixture: the bricks' record holds more than 16 instances: {}", run.len());
        assert!(run.iter().all(|&i| case_of(i).is_some_and(|c| c.big)), "fixture: the record holds the bricks alone");
        let want: Vec<u32> = run.iter().copied().filter(|&i| case_of(i).unwrap().expect == Drawn).collect();
        assert_eq!(want.len(), 9, "fixture: all nine shown bricks are listed in the record");
        assert_eq!(*kept, want, "the record draws its shown bricks, in its order (instances {run:?})");
        assert_eq!([out[0], out[2], out[3]], [src[0], src[2], src[3]], "the record's faces are unchanged");
    }
    assert!(big_runs > 0, "fixture: a record draws the bricks");
    audit.finish();
}

// --- 5. a wrapped world ---------------------------------------------------------------------------

/// Requirement 5: camera A moved one lap's worth round the seam (its middle at x 40, the picture
/// x 28..52: home places 28..40, then 0..12 on the next lap). A brick at home x 10, a brick at
/// home 5 and a plant rooted at home 4 are off the picture at home but in it on the next lap:
/// drawn (and seen in the cull-off picture). A brick at home 16 (its copy at 56, 3.5 voxels past
/// the right edge, and 12 short of the left at home) is skipped. The picture is the cull-off
/// one. A cull that tested the home place would skip the first three: holes.
#[test]
fn a_lap_copy_is_tested_where_the_picture_shows_it() {
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let view = parallel([40.0, 12.0, 18.0], false, 0.25);
    let off = shot(&audit.rig, &mut audit.core, &view, false, four());
    let on = shot(&audit.rig, &mut audit.core, &view, true, four());
    if let Some(why) = difference(&off, &on) {
        panic!("across the seam: {why}");
    }
    let d = drawn(&audit.rig, &audit.core).expect("the camera's records were culled");
    assert!(d.remapped, "the entry cull ran");
    let named = |name: &str, at: [f32; 3]| cases.iter().find(|c| c.name == name && c.at == at).unwrap();
    let slot = plants().iter().position(|g| g.name == "plant off the left edge").unwrap() as u32;
    assert!(off.surface.iter().any(|&s| crate::wgpu_backend::life_feed::plant_pick_slot(s) == Some(slot)),
        "fixture: the plant's lap copy is seen in the cull-off picture");
    for case in [named("brick in the picture", [10.0, 12.0, 1.0]), named("brick off the left edge", [5.0, 8.0, 1.0]), named("plant off the left edge", [4.0, 12.0, 1.0])] {
        assert_eq!(d.drawn(&cases, case), Some(true), "{} (home {:?}) is drawn on the lap the picture shows", case.name, case.at);
    }
    let far = named("brick in the picture", [16.0, 12.0, 1.0]);
    assert_ne!(d.drawn(&cases, far), Some(true), "the brick at home 16 shows on no lap: not drawn");
    audit.finish();
}

// --- 6. nothing else depends on the camera draws being whole ----------------------------------

/// Requirement 6 (grown plants casting into the fine sun map, `set_fine_shadow_plants`): a tall
/// plant off the picture's right edge (skipped by the cull) whose shadow falls on the ridge's
/// face in the picture, and a glowing plant 3 pixels off its left edge
/// (skipped). With the cull on the picture is the cull-off one; and the picture without each of
/// them (same pass, cull off) differs from the picture with it, so what they cast or light is in
/// the picture (for the glow this is reported, not required: the rig's terrain glow is off).
#[test]
fn an_entry_the_cull_skips_still_casts_its_shadow() {
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances.clone()) else { return };
    // A grown plant casts into the fine sun map with this switch (off, its coarse cells cast).
    audit.core.set_fine_shadow_plants(true);
    let (off, on, d) = camera_a_pair(&mut audit);
    let shadow = cases.iter().find(|c| c.name.starts_with("tall plant off")).unwrap();
    let glow = cases.iter().find(|c| c.name.starts_with("glowing plant")).unwrap();
    assert_eq!(d.drawn(&cases, shadow), Some(false), "fixture: the shadow plant is listed and the cull skips it");
    assert_eq!(d.drawn(&cases, glow), Some(false), "fixture: the glowing plant is listed and the cull skips it");
    if let Some(why) = difference(&off, &on) {
        panic!("with the shadow plant skipped: {why}");
    }
    let without = |audit: &mut Audit, name: &str| {
        let keep: Vec<FineInstance> = cases.iter().zip(&instances).filter(|(c, _)| c.name != name).map(|(_, i)| i.clone()).collect();
        audit.core.set_fine_instances(keep, Default::default(), Some(0));
        let s = shot(&audit.rig, &mut audit.core, &camera_a(), false, four());
        audit.core.set_fine_instances(instances.clone(), Default::default(), Some(0));
        s
    };
    let no_shadow = without(&mut audit, shadow.name);
    let cast = changes(&off.rgba, &no_shadow.rgba, 4);
    assert!(!cast.is_empty(), "fixture: the off-picture plant's shadow shows in the picture");
    let in_picture = cast.iter().filter(|&&i| (i as u32 % PIC.0) < 92).count();
    eprintln!("the shadow plant changes {} pixels ({in_picture} away from the right edge)", cast.len());
    let no_glow = without(&mut audit, glow.name);
    eprintln!("the glowing plant changes {} pixels of the picture", changes(&off.rgba, &no_glow.rgba, 4).len());
    audit.finish();
}

// --- 7. sizes change --------------------------------------------------------------------------------

/// Requirement 7: two cores made the same way, one with the cull and one without. Their first
/// pictures (the cover not yet settled), then a picture with 320 more bricks (the cull's buffers
/// must grow), one with no fine entries at all, one back to the scene, and the first picture
/// after both cores are made again at the large size: each the same with and without the cull.
#[test]
fn growth_none_and_a_remade_core_draw_the_cull_off_picture() {
    let (_, instances) = scene_parts();
    let Some((mut audit, draw, ground)) = world(instances.clone()) else { return };
    let mut plain_core = twin(&audit, &draw, &ground, scene(instances.clone()));
    let view = camera_a();
    let pair = |audit: &mut Audit, plain_core: &mut RenderCore, label: &str| {
        let on = shot(&audit.rig, &mut audit.core, &view, true, four());
        let off = shot(&audit.rig, plain_core, &view, false, four());
        let d = drawn(&audit.rig, &audit.core);
        if let Some(why) = difference(&off, &on) {
            panic!("{label}: {why}");
        }
        d.map_or(0, |d| d.listed.len())
    };
    let first = pair(&mut audit, &mut plain_core, "the first picture");
    let settled = pair(&mut audit, &mut plain_core, "the second picture");
    let mut many = instances.clone();
    for i in 0..320u64 {
        let at = [(i % 40) as f32, [4.0, 7.0, 10.0, 13.0][(i / 40 % 4) as usize], [2.0, 19.0][(i / 160) as usize]];
        many.push(FineInstance { key: 0x1E_0000 + i, model: BRICK, place: FinePlace::Meadow { pos: at, layered: true, still: true } });
    }
    for core in [&mut audit.core, &mut plain_core] {
        core.set_fine_instances(many.clone(), Default::default(), Some(0));
    }
    let grown = pair(&mut audit, &mut plain_core, "320 bricks more");
    let grown = grown.max(pair(&mut audit, &mut plain_core, "320 bricks more, settled"));
    eprintln!("listed camera instances: first {first}, settled {settled}, grown {grown}");
    assert!(grown > 2 * settled.max(16), "fixture: the grown picture lists many more instances ({grown} after {settled})");
    for core in [&mut audit.core, &mut plain_core] {
        core.set_fine_instances(Vec::new(), Default::default(), Some(0));
    }
    pair(&mut audit, &mut plain_core, "no fine entries");
    for core in [&mut audit.core, &mut plain_core] {
        core.set_fine_instances(instances.clone(), Default::default(), Some(0));
    }
    pair(&mut audit, &mut plain_core, "back from none");
    pair(&mut audit, &mut plain_core, "back from none, settled");
    // Made again: each core's first picture, at the large size.
    audit.core = twin(&audit, &draw, &ground, scene(many.clone()));
    plain_core = twin(&audit, &draw, &ground, scene(many));
    pair(&mut audit, &mut plain_core, "the first picture of a remade core");
    pair(&mut audit, &mut plain_core, "the second picture of a remade core");
    audit.finish();
}

// --- 8. the switch ------------------------------------------------------------------------------------

/// Requirement 8, run with `CUBARIUM_FINE_ENTRY_CULL=0` (read once a process; skipped with a
/// note when the switch is on): the cull does what it did before the package. Camera A: the
/// picture is the cull-off one, no draw reads through the entry cull's list, every layer-A
/// record of more than 16 instances is drawn whole (as listed), and the plants and bricks off
/// the picture are drawn.
#[test]
fn switched_off_the_cull_keeps_big_records_and_off_picture_boxes() {
    if crate::wgpu_backend::life_feed::entry_cull_on() {
        eprintln!("skipped: run with CUBARIUM_FINE_ENTRY_CULL=0 (the switch is on in this process)");
        return;
    }
    let (cases, instances) = scene_parts();
    let Some((mut audit, _, _)) = world(instances) else { return };
    let (off, on, d) = camera_a_pair(&mut audit);
    if let Some(why) = difference(&off, &on) {
        panic!("switched off, camera A: {why}");
    }
    assert!(!d.remapped && audit.core.culled_remap().is_none(), "switched off, no draw reads the entry cull's list");
    let big: Vec<_> = d.a_records.iter().filter(|(src, _, _)| src[1] > 16).collect();
    assert!(!big.is_empty(), "fixture: a record of more than 16 instances");
    for (src, out, _) in big {
        assert_eq!(src, out, "switched off, a record of more than 16 instances is drawn whole");
    }
    for case in cases.iter().filter(|c| c.class != Class::Sphere && c.expect == Skipped && !c.name.contains("behind")) {
        if let Some(drew) = d.drawn(&cases, case) {
            assert!(drew, "switched off, {} (off the picture) is drawn", case.name);
        }
    }
    audit.finish();
}
