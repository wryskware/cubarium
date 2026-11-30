//! SUN-MAP-TESTS: the device's sure answers at the edges of SUN-MAP-SHARE's rules, against the
//! device's own march. One scene holds a step's inner corner with casters level with, one
//! cell sunward of and one anti-sunward of its tread (corners), a wall a cell thick and a lone
//! pillar (square), and a terrain column, a log, a hard and a soft interim animal, a whole
//! trunk, a trunk with a fading cell, crown cells (some letting sun through by their hash,
//! one fading) and a crown heart (own). Under two slanted suns, a low one and one in the x-y
//! plane (the wall edge-on):
//! - each ask of a dense set (the floor every eighth of a voxel, every face of every caster
//!   on a grid with its edges and corners, from the cell across and from the cell itself) is
//!   put to `rcSunMap` and to `rcSun` with the map not asked (the march, cast along the map's
//!   sun as an unsure ask's ray is); a sure answer must be the march's;
//! - an ask from inside a whole cell that is not terrain is answered dark (`smOwnShade`), and
//!   one from inside terrain is never answered lit;
//! - the picture with the map on is the picture with it off, pixel for pixel (the march's).
//!
//! The oracle is the march, compiled from the same source with the map's one call put out
//! of reach (as `sun_map_device.rs`'s oracle is), so its answer never reads the map, and made
//! to walk every cell (`SKIP` off). Where the march that skips empty bricks (the renderer's)
//! differs from that walk and the map sides with the walk, the ask is reported apart: the
//! picture would change with the map on there, but the cause is the skip (`rcSkip`), not the
//! map.
//! GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::super::{self as core};
use super::mesh_glyphs::{leafy_rig, load_leafy, mesh_shot, stamp};
use super::sun_map_read::{differing, mesh, on, settled};
use super::*;
use crate::voxel::{PART_ANIMAL_INTERIM, PART_CROWN, PART_CROWN_HEART, PART_LOG, PART_TRUNK};
use crate::wgpu_backend::life_feed::read_words;
use crate::wgpu_backend::render_core::SunPath;

/// The scene. The floor's top is y = 2 (cells y = 0, 1).
/// - Corners: an L-shaped step a cell high round an inner corner, cells at y = 2 where x >= 9
///   or z >= 7 over x 2..16, z 2..12 (the corner's tread cell (8, 2, 6)); above the tread by
///   the x riser's foot cells at x = 8 (level with the tread's last column), x = 7 (one
///   sunward of it under a sun from -x) and on the riser at x = 9 (one anti-sunward), and the
///   same along z by the z riser.
/// - Square: a wall x 24..26, y 2..5 at z = 5; a pillar y 2..5 at (30, 6).
/// - Own, along z = 18: a terrain column (4), a log (8), a hard interim animal (10), a soft
///   one (12), a whole trunk (14, y 2..5), a trunk whose cell at y = 3 fades (16), crown cells
///   x 20..25, z 17..20 at y = 4 (some let sun through by their hash, the one at (21, 4, 18)
///   fades) and a crown heart at (27, 3, 18).
fn edges() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 2..16 {
        for z in 2..12 {
            if x >= 9 || z >= 7 {
                s.solid(x, 2, z, 2);
            }
        }
    }
    for (x, y, z) in [(8, 3, 3), (7, 3, 4), (9, 3, 2), (4, 3, 6), (5, 3, 5), (3, 3, 7)] {
        s.solid(x, y, z, 3);
    }
    for x in 24..26 {
        for y in 2..5 {
            s.solid(x, y, 5, 2);
        }
    }
    for y in 2..5 {
        s.solid(30, y, 6, 2);
    }
    for y in 2..5 {
        s.solid(4, y, 18, 1);
    }
    stamp(&mut s, 8, 2, 18, PART_LOG, 0, 0.0);
    stamp(&mut s, 10, 2, 18, PART_ANIMAL_INTERIM, 3, 0.0);
    stamp(&mut s, 12, 2, 18, PART_ANIMAL_INTERIM, 0, 0.2);
    for y in 2..5 {
        stamp(&mut s, 14, y, 18, PART_TRUNK, 0, 0.0);
        stamp(&mut s, 16, y, 18, PART_TRUNK, 0, 0.0);
    }
    for x in 20..25 {
        for z in 17..20 {
            stamp(&mut s, x, 4, z, PART_CROWN, (x + 2 * z) as u8 % 4, 0.5);
        }
    }
    stamp(&mut s, 27, 3, 18, PART_CROWN_HEART, 0, 0.0);
    s
}

/// The fading cells: the trunk's at (16, 3, 18) and the crown's at (21, 4, 18), half way.
fn fading() -> Vec<crate::voxel::EmitCell> {
    [(16, 3, 18), (21, 4, 18)]
        .map(|(x, y, z)| {
            let mut e = crate::voxel::EmitCell::none(idx(x, y, z) as u32);
            e.plant = Some(0.5);
            e
        })
        .to_vec()
}

/// The asks: the floor's top every eighth of a voxel (from the cell above it, or from the
/// caster standing there); every face of every cell above the floor on a grid with its
/// edges and corners, from the cell across and from the cell itself. And, apart, asks on
/// the floor's faces at the strip's -z end from the cells past it (`strip_end`), and asks
/// made as a figure makes them (`lifted`).
fn asks(scene: &Scene) -> (Vec<([f32; 3], [i32; 3])>, Vec<([f32; 3], [i32; 3])>, Vec<([f32; 3], [i32; 3], [f32; 3])>) {
    let mut out = Vec::new();
    for i in 8..38 * 8 {
        for k in 8..22 * 8 {
            let p = [i as f32 / 8.0 + 1.0 / 16.0, 2.0, k as f32 / 8.0 + 1.0 / 16.0];
            out.push((p, [p[0].floor() as i32, 2, p[2].floor() as i32]));
        }
    }
    const GRID: [f32; 6] = [0.0, 1e-4, 0.3, 0.6, 1.0 - 1e-4, 1.0];
    for z in 0..D {
        for y in 2..H {
            for x in 0..W {
                if scene.cells[idx(x, y, z)] == VoxelTexel::default() {
                    continue;
                }
                let c = [x as i32, y as i32, z as i32];
                for (axis, dir) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                    let mut across = c;
                    across[axis] += dir;
                    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                    for i in GRID {
                        for j in GRID {
                            let mut p = c.map(|v| v as f32);
                            p[axis] += if dir > 0 { 1.0 } else { 0.0 };
                            p[a] += i;
                            p[b] += j;
                            out.push((p, across));
                            out.push((p, c));
                        }
                    }
                }
            }
        }
    }
    let mut strip_end = Vec::new();
    for x in 2..38 {
        for (y, f) in [(0, 0.5), (1, 0.5), (1, 0.9)] {
            strip_end.push(([x as f32 + 0.5, y as f32 + f, 0.0], [x as i32, y, -1]));
        }
    }
    (out, strip_end, lifted())
}

/// SUN-MAP-FIX2: asks as `rcFigLit` (rcore_figure.wgsl) makes them for a figure's face at `q`
/// with normal `n`: the point `q + 0.01 n` from the cell `floor(q + 0.5 n)`, which is not the
/// cell the point is in where `q` lies within half a voxel of the face's side of its cell.
/// Points `q` in the open air over the floor round every caster of [`edges`], at fractions
/// that put none on a cell's face, each with the six normals (`rcFigLit` asks only for those
/// turned to the sun: the test keeps those). Each `(point, cell, normal)`.
fn lifted() -> Vec<([f32; 3], [i32; 3], [f32; 3])> {
    let mut out = Vec::new();
    for x in 1..38 {
        for z in 1..22 {
            for y in 2..6 {
                for f in [[0.31, 0.27, 0.62], [0.77, 0.58, 0.19], [0.12, 0.84, 0.43]] {
                    let q = [x as f32 + f[0], y as f32 + f[1], z as f32 + f[2]];
                    for (axis, dir) in [(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)] {
                        let mut n = [0.0f32; 3];
                        n[axis] = dir;
                        let p = std::array::from_fn(|a| q[a] + n[a] * 0.01);
                        out.push((p, std::array::from_fn(|a| (q[a] + n[a] * 0.5).floor() as i32), n));
                    }
                }
            }
        }
    }
    out
}

/// Whether the sun ray from `p` passes within 2e-4 voxel of a cell's edge (two lattice planes
/// at once) before it leaves the scene's top, from its start on: a ray from a point on an
/// edge, or one that meets an edge further on (a sun and a point whose numbers stand in a
/// ratio of small whole numbers, as the test's do). There two cells touch the ray at a point
/// alone, and which of them a march takes is a matter of `f32` and of the order it steps its
/// axes in (`rcSkip` takes `floor` at the brick's border, the walk its own sums).
fn grazes(p: [f32; 3], sun: [f32; 3]) -> bool {
    let (p, s) = (p.map(f64::from), sun.map(f64::from));
    let near = |v: f64| (v - v.round()).abs() < 2e-4;
    let t_end = (f64::from(H) - p[1]) / s[1];
    (0..3).any(|a| {
        if s[a].abs() < 1e-9 {
            // Along a plane of the lattice: each crossing of another axis is on an edge.
            return near(p[a]);
        }
        let (x0, x1) = (p[a], p[a] + s[a] * t_end);
        (x0.min(x1).floor() as i64..=x0.max(x1).ceil() as i64).any(|k| {
            let t = (k as f64 - p[a]) / s[a];
            (-1e-9..=t_end).contains(&t) && (0..3).any(|b| b != a && near(p[b] + s[b] * t))
        })
    })
}

/// Which march [`probe_by`] puts beside the map.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// The renderer's: empty bricks skipped (`rcSkip`).
    Skip,
    /// Every cell walked (`SKIP` off).
    Every,
    /// Empty bricks skipped by `rcSkip` as it was before SUN-MAP-FIX2 (`floor` alone along the
    /// axes it does not leave the brick by).
    SkipBefore,
}

/// The line SUN-MAP-FIX2 added to `rcSkip`.
const SKIP_FIX: &str = "n = select(c, select(min(n, c), max(n, c), st > vec3(0)), abs(d) > vec3(1e-7));";

/// Each ask's answers on the device: `[map, march, opacity of its own cell, its own cell
/// terrain (1) or not (0)]`. The map is `rcSunMap`; the march is `rcSun` with the map's call
/// replaced by none, its ray cast along the map's sun, skipping empty bricks as the renderer's
/// does ([`probe_by`] with `every_cell` walks every cell instead).
fn probe(rig: &Rig, c: &RenderCore, asks: &[([f32; 3], [i32; 3])]) -> Vec<[f32; 4]> {
    probe_by(rig, c, asks, Walk::Skip)
}

fn probe_by(rig: &Rig, c: &RenderCore, asks: &[([f32; 3], [i32; 3])], walk: Walk) -> Vec<[f32; 4]> {
    let mut core_src = core::source().unwrap();
    let ask = "let mapped = smOn();";
    assert_eq!(core_src.matches(ask).count(), 1, "rcSun no longer asks the map as the oracle expects");
    if walk == Walk::SkipBefore {
        assert_eq!(core_src.matches(SKIP_FIX).count(), 1, "rcSkip no longer reads SUN-MAP-FIX2's line");
        core_src = core_src.replacen(SKIP_FIX, "", 1);
    }
    let every_cell = walk == Walk::Every;
    let src = format!(
        "{}\n{}",
        core_src.replacen(ask, "let mapped = false; L = smSun();", 1),
        String::from(r#"
@group(2) @binding(24) var<storage,read_write> smProbeAsks: array<vec4<f32>>;
@compute @workgroup_size(64) fn sunMapProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    EVERY_CELL
    let i = gid.x;
    if (i < arrayLength(&smProbeAsks) / 2u) {
        let p = smProbeAsks[2u * i].xyz;
        let cell = vec3<i32>(smProbeAsks[2u * i + 1u].xyz);
        let m = rcSunMap(p, cell);
        let ray = rcSun(p, cell);
        var terrain = 0.0;
        if (cell.y >= 0 && cell.y < TOP && !offZ(cell.z) && solidV(at(cell.x, cell.y, cell.z))) { terrain = 1.0; }
        smProbeAsks[2u * i] = vec4(f32(m), ray, rcOpacity(cell), terrain);
    }
}"#)
        .replace("EVERY_CELL", if every_cell { "SKIP = false;" } else { "" })
    );
    let p = rig.r.params();
    let constants = core::life::module_constants(&src, core::Specialization(core::CorePipelines::spec_of(&p)), p.wrap_z).unwrap();
    let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let gpu = &rig.gpu;
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
    let layout = core::layout(gpu, "sun map probe", &[core::entry(24, core::storage_buffer(false), wgpu::ShaderStages::COMPUTE)]);
    let (world_layout, world) = rig.r.world_inputs().unwrap();
    let pipe = core::compute(gpu, "sun map probe", &module, "sunMapProbe", &[Some(world_layout), Some(&c.cam_layout), Some(&layout)], &constants);
    let words: Vec<f32> = asks.iter().flat_map(|&(p, cell)| [p[0], p[1], p[2], 0.0, cell[0] as f32, cell[1] as f32, cell[2] as f32, 0.0]).collect();
    let buf = gpu.buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (words.len() * 4) as u64,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&words));
    let group = core::group(gpu, "sun map probe", &layout, &[(24, buf.as_entire_binding())]);
    let mut enc = gpu.encoder("sun map probe");
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &c.cam_group, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.dispatch_workgroups((asks.len() as u32).div_ceil(64), 1, 1);
    }
    gpu.queue.submit([enc.finish()]);
    let back = read_words(gpu, &buf, buf.size()).unwrap();
    (0..asks.len()).map(|i| std::array::from_fn(|k| f32::from_bits(back[8 * i + k]))).collect()
}

fn set_sun(rig: &mut Rig, sun: [f32; 3]) {
    let mut l = crate::weather::noon(&rig.r.params());
    l.sun = sun;
    rig.r.force_look_for_test(l);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
}

/// **At each rule's edge the device's sure answers are its march's, its own-cell rule darkens
/// every whole non-terrain cell's asks, and its picture with the map on is the one with it
/// off, pixel for pixel.** See the module's notes. Then, apart, **a face at the strip's end
/// asked from past it** (`sun_map/model_indep.rs`
/// `a_face_at_a_strips_end_asked_from_past_it_is_the_marchs`): the march stops past the end
/// and calls it lit, so the map must not call it dark; and the asks where the march that skips
/// empty bricks differs from its walk of every cell. Neither kind is asked by a drawn face
/// (`rcLit` casts only for a face turned to the sun, and a face past the strip's end turned to
/// it sends its ray out of the strip; a face's asks sit at its texel centres, never on a cell
/// edge): a picture of the strip's end with the map off and on differed at no pixel.
///
/// SUN-MAP-FIX2 states both laws exactly:
/// - the strip's end: the map leaves an ask from a cell off the world to the ray (-1), as no
///   texel speaks of such a cell (the hardware's ray from there does not stop at the end);
/// - the skip: the march that skips empty bricks is the walk of every cell at every ask whose
///   ray passes no cell's edge ([`grazes`]), the figure's asks among them ([`lifted`]: a point
///   half a voxel off its cell, where `rcSkip`'s `floor` before SUN-MAP-FIX2 put the ray back
///   in the cell the walk had left: a fixture count below), and the fix leaves the skipping
///   march's answer as it was at every face ask whose ray passes no edge. A ray that passes a
///   cell's edge (from its start, an ask on an edge, or further on) touches the cells round it
///   at that point alone, and the two marches may take them in another order: those are
///   reported, not held to. No asker of the renderer starts on an edge but by a coincidence of
///   `f32` (faces ask at texel centres; figures, water and fine models at points of a
///   continuous surface), and a ray meets one further on only where the sun's and the point's
///   numbers stand in a ratio of whole numbers.
#[test]
fn the_devices_sure_answers_are_its_marchs_at_each_rules_edge() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let mut rig = leafy_rig(gpu);
    let scene = edges();
    load_leafy(&mut rig, &scene);
    rig.r.set_emit_cells(&fading());
    let mut core = rig.core();
    let look = mesh(SunPath::March);
    let views = [
        ("slanted", CoreCamera::perspective([18.0, 2.0, 12.0], 210.0, 40.0, 40.0, 40.0).view(PIC)),
        ("straight down", CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 26.0).view(PIC)),
    ];
    let (asked, strip_end, lifted) = asks(&scene);
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / l)
    };
    let suns = [
        ("slanted from +x and +z", unit([0.62, 0.74, 0.25])),
        ("slanted from -x and -z", unit([-0.55, 0.70, -0.45])),
        ("low, 10 degrees", unit([-0.925, 0.174, 0.337])),
        ("in the x-y plane (the wall edge-on)", unit([0.8, 1.0, 0.0])),
    ];
    let mut failures = Vec::new();
    let mut ends = Vec::new();
    let mut edge_skips = Vec::new();
    let (mut lit, mut dark, mut own) = (0, 0, 0);
    // The figure's asks where `rcSkip` before SUN-MAP-FIX2 differed from the walk, and the face
    // asks where the fix changed the skip's answer, both of rays that pass no cell's edge.
    let (mut before_lifted, mut lifted_asked, mut moved) = (0, 0, Vec::new());
    for (name, sun) in suns {
        set_sun(&mut rig, sun);
        let offs: Vec<Shot> = views.iter().map(|(_, v)| mesh_shot(&rig, &mut core, &scene, v, look)).collect();
        for ((what, view), off) in views.iter().zip(&offs) {
            let on_shot = settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, view, on(look)));
            let n = differing(&on_shot, off);
            if n > 0 {
                failures.push(format!("{name}, {what}: the picture with the map on differs from the march's at {n} pixels"));
            }
        }
        // The map now stands over the straight-down view's window, the whole scene.
        let got = probe(&rig, &core, &asked);
        let walked = probe_by(&rig, &core, &asked, Walk::Every);
        let before = probe_by(&rig, &core, &asked, Walk::SkipBefore);
        for (((&(p, cell), &[m, ray, opacity, terrain]), every), old) in asked.iter().zip(&got).zip(&walked).zip(&before) {
            let walk = every[1];
            lit += usize::from(m == 1.0);
            dark += usize::from(m == 0.0);
            let wrong = (m == 1.0 && walk < 1.0) || (m == 0.0 && walk > 0.0);
            let whole_own = terrain == 0.0 && opacity >= 1.0;
            own += usize::from(whole_own);
            if wrong || (whole_own && m != 0.0) || (terrain == 1.0 && m == 1.0) {
                failures.push(format!("{name}: ask {p:?} from {cell:?}: map {m}, march {walk} (skipping bricks {ray}), own cell opacity {opacity}, terrain {terrain}"));
            }
            if ray != walk {
                let line = format!("{name}: ask {p:?} from {cell:?}: map {m}, the march walking every cell {walk}, skipping empty bricks {ray}");
                if grazes(p, sun) { edge_skips.push(line) } else { failures.push(line) }
            }
            if old[1] != ray && !grazes(p, sun) {
                moved.push(format!("{name}: ask {p:?} from {cell:?}: skipping empty bricks {ray}, before SUN-MAP-FIX2 {}", old[1]));
            }
        }
        let lifted: Vec<_> = lifted.iter().filter(|(_, _, n)| (0..3).map(|a| n[a] * sun[a]).sum::<f32>() > 0.0).map(|&(p, c, _)| (p, c)).collect();
        lifted_asked += lifted.len();
        let fig = probe(&rig, &core, &lifted);
        let fig_walked = probe_by(&rig, &core, &lifted, Walk::Every);
        let fig_before = probe_by(&rig, &core, &lifted, Walk::SkipBefore);
        for (((&(p, cell), got), every), old) in lifted.iter().zip(&fig).zip(&fig_walked).zip(&fig_before) {
            if got[1] != every[1] && !grazes(p, sun) {
                failures.push(format!("{name}: a figure's ask {p:?} from {cell:?}: the march walking every cell {}, skipping empty bricks {}", every[1], got[1]));
            }
            before_lifted += usize::from(old[1] != every[1] && !grazes(p, sun));
        }
        for (&(p, cell), &[m, ray, ..]) in strip_end.iter().zip(&probe(&rig, &core, &strip_end)) {
            if m != -1.0 {
                ends.push(format!("{name}: ask {p:?} from {cell:?}: map {m}, march {ray}"));
            }
        }
    }
    rig.no_errors();
    eprintln!("sure answers: {lit} lit, {dark} dark of {} asks under each of {} suns; {own} asks from inside a whole non-terrain cell", asked.len(), suns.len());
    eprintln!(
        "asks whose ray passes a cell's edge where the march skipping empty bricks differs from its walk of every cell (reported, not held to): {}: {:#?}",
        edge_skips.len(),
        &edge_skips[..edge_skips.len().min(4)]
    );
    eprintln!("a figure's asks where rcSkip before SUN-MAP-FIX2 differed from the walk: {before_lifted} of {lifted_asked} under {} suns", suns.len());
    assert!(failures.is_empty(), "{} failures: {:#?}", failures.len(), &failures[..failures.len().min(13)]);
    assert!(lit > 0 && dark > 0 && own > 0, "fixture: the map answered nothing one way, or no ask stood in a whole non-terrain cell");
    assert!(before_lifted > 0, "fixture: no figure's ask on which rcSkip before SUN-MAP-FIX2 differed from the walk");
    // The reason the two failing assertions of SUN-MAP-TESTS read so now: see the test's notes.
    assert!(ends.is_empty(), "{} asks from past the strip's end answered by the map (it must leave them to the ray): {:#?}", ends.len(), &ends[..ends.len().min(4)]);
    assert!(moved.is_empty(), "{} asks whose ray passes no cell's edge and whose skipping march SUN-MAP-FIX2 changed: {:#?}", moved.len(), &moved[..moved.len().min(4)]);
}


