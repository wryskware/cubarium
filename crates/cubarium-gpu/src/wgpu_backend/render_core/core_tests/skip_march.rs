//! SUN-MAP-OUT-TESTS: the march that skips empty bricks (`rcSkip`, rcore.wgsl) answers what a
//! walk of every cell answers, for the sun's march (`rcSun`), at the asks that once broke it.
//!
//! The law: `rcSun` from `(p, cell)` with empty 16^3 and 4^3 bricks skipped is `rcSun` from the
//! same ask walking every cell (`SKIP` off), the cells it starts from included. The skip may
//! only save steps; it never puts the ray back in a cell the walk has left, never moves it to a
//! cell beside the walk's, never skips a brick holding a caster.
//!
//! The oracle is the device's own `rcSun` with `SKIP` set false in a probe kernel (one cell at
//! a time; no brick is read), never the skipping march's own answer. Both run in one probe
//! compiled from the core's source, so the only difference between them is the skip. Hand-
//! worked answers under a sun straight up pin the oracle itself (a cell under an opaque caster
//! is dark, under a hole is lit, under a half-faded trunk is part lit).
//!
//! The asks sit on the edges `rcSkip`'s guard (the line that keeps a ray off cells behind the
//! one it starts in) exists for:
//! - a figure's asks (as `rcFigLit` makes them): the point `q + 0.01 n` from the cell
//!   `floor(q + 0.5 n)`, which lies up to half a voxel outside that cell;
//! - asks on every face of open cells in empty bricks, from the cell itself, so a ray starts
//!   on its cell's far face (and its near one), at every brick border on x and z, either side;
//! - suns straight up (along an axis), in the x-y plane (z zero), along the diagonal, slanted
//!   from +x +z and from -x -z, and low (10 degrees), so the ray leaves bricks by each axis and
//!   sign it can (a sun is above the horizon: y only rises);
//! - in the way: an opaque checkerboard and a checkerboard of plants (whole trunks, trunks half
//!   faded, crowns letting some sun through by their hash, logs, hard interim animals), so a ray
//!   moved by one cell meets another answer; posts in the ask layer (rock, a trunk with a faded
//!   cell); a second caster layer high up, reached across empty 16^3 bricks.
//!
//! The one allowance is the old SUN-MAP-TESTS one, a step narrower ([`grazes`]): a ray that
//! passes within 2e-4 voxel of a cell's edge (two lattice planes it crosses at once) touches the
//! cells round that edge at a point alone, and which of them a march takes there is the float's
//! last bit and its axis order. Those asks are counted and printed, not held to.
//! GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::super::{self as core};
use super::mesh_glyphs::{leafy_rig, load_leafy, stamp};
use super::*;
use crate::voxel::{EmitCell, PART_ANIMAL_INTERIM, PART_CROWN, PART_LOG, PART_TRUNK};
use crate::wgpu_backend::life_feed::read_words;

/// The opaque checkerboard's layer, the plants' and the high layer's.
const LOW: u32 = 8;
const HIGH: u32 = 20;

/// What stands at a plant checker cell (x >= 20, `(x + z)` even, y = [`LOW`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Plant {
    Trunk,
    Fading,
    Crown,
    Log,
    Animal,
}

fn plant_at(x: u32, z: u32) -> Plant {
    match (x / 2 + z) % 5 {
        0 => Plant::Trunk,
        1 => Plant::Fading,
        2 => Plant::Crown,
        3 => Plant::Log,
        _ => Plant::Animal,
    }
}

/// The scene. The floor's top is y = 2 (cells y = 0, 1). The ask layers are y 4..8 (4^3 bricks
/// empty but for two posts) and y 16..18 (16^3 bricks x 0..16 and 32..40 empty).
/// - y = 8 (a 4^3 brick's bottom row): x 0..20 an opaque checkerboard (`(x + z)` even); x 20..40
///   a plant checkerboard ([`plant_at`]).
/// - y = 20, x 16..32: an opaque checkerboard (`(x + z)` odd), over the plants' and the rock's
///   border and nothing else in its 16^3 bricks' row.
/// - Posts in the ask layer: rock at (9, 2..7, 9); a trunk at (29, 2..7, 13) whose cell at
///   y = 5 fades half way.
fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for z in 0..D {
        for x in 0..W {
            if (x + z) % 2 == 0 {
                if x < 20 {
                    s.solid(x, LOW, z, 2);
                } else {
                    match plant_at(x, z) {
                        Plant::Trunk | Plant::Fading => stamp(&mut s, x, LOW, z, PART_TRUNK, 0, 0.0),
                        Plant::Crown => stamp(&mut s, x, LOW, z, PART_CROWN, ((x + 2 * z) % 4) as u8, 0.5),
                        Plant::Log => stamp(&mut s, x, LOW, z, PART_LOG, 0, 0.0),
                        Plant::Animal => stamp(&mut s, x, LOW, z, PART_ANIMAL_INTERIM, 3, 0.0),
                    }
                }
            } else if (16..32).contains(&x) {
                s.solid(x, HIGH, z, 2);
            }
        }
    }
    for y in 2..7 {
        s.solid(9, y, 9, 1);
        stamp(&mut s, 29, y, 13, PART_TRUNK, 0, 0.0);
    }
    s
}

/// The half-faded plant cells: every [`Plant::Fading`] checker cell and the post's (29, 5, 13).
fn fading() -> Vec<EmitCell> {
    let mut cells: Vec<(u32, u32, u32)> = vec![(29, 5, 13)];
    for z in 0..D {
        for x in 20..W {
            if (x + z) % 2 == 0 && plant_at(x, z) == Plant::Fading {
                cells.push((x, LOW, z));
            }
        }
    }
    let mut out: Vec<EmitCell> = cells
        .into_iter()
        .map(|(x, y, z)| {
            let mut e = EmitCell::none(idx(x, y, z) as u32);
            e.plant = Some(0.5);
            e
        })
        .collect();
    out.sort_by_key(|e| e.cell);
    out
}

/// One ask: a point, the cell it is asked from, and which edge it stands for.
type Ask = ([f32; 3], [i32; 3], &'static str);

/// A figure's asks (`rcFigLit`): points `q` in the open air of the ask layers, at fractions that
/// put none on a cell's face, with each of the six normals `n`: the point `q + 0.01 n` from the
/// cell `floor(q + 0.5 n)`, up to half a voxel outside it. Each with its normal (a figure asks
/// only for a face turned to the sun).
fn figure_asks() -> Vec<(Ask, [f32; 3])> {
    let mut out = Vec::new();
    for y in [4, 5, 6, 7, 16, 17] {
        for z in 0..D {
            for x in 0..W {
                for f in [[0.31, 0.27, 0.62], [0.77, 0.58, 0.19], [0.12, 0.84, 0.43]] {
                    let q = [x as f32 + f[0], y as f32 + f[1], z as f32 + f[2]];
                    for (axis, dir) in [(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)] {
                        let mut n = [0.0f32; 3];
                        n[axis] = dir;
                        let p = std::array::from_fn(|a| q[a] + n[a] * 0.01);
                        let cell = std::array::from_fn(|a| (q[a] + n[a] * 0.5).floor() as i32);
                        out.push(((p, cell, "a figure's ask, up to half a voxel off its cell"), n));
                    }
                }
            }
        }
    }
    out
}

/// Asks on every face of the open cells of rows y = 4, 7 and 16 (every x and z, so every 4^3
/// brick border on x and z, either side), at two points of each face, from the cell itself: the
/// ray starts on its cell's far face or its near one, as the sun goes.
fn face_asks() -> Vec<Ask> {
    let mut out = Vec::new();
    for y in [4, 7, 16] {
        for z in 0..D as i32 {
            for x in 0..W as i32 {
                let c = [x, y, z];
                for (axis, far) in [(0, true), (0, false), (1, true), (1, false), (2, true), (2, false)] {
                    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                    for (i, j) in [(0.31f32, 0.62f32), (0.62, 0.31)] {
                        let mut p = c.map(|v| v as f32);
                        p[axis] += if far { 1.0 } else { 0.0 };
                        p[a] += i;
                        p[b] += j;
                        out.push((p, c, "an ask on a face of its own cell"));
                    }
                }
            }
        }
    }
    out
}

/// Whether the sun ray from `p` passes within 2e-4 voxel of a cell's edge (two lattice planes
/// at once) before it leaves the scene's top, from its start on (SUN-MAP-TESTS' allowance, as
/// narrow). There two cells touch the ray at a point alone, and which of them a march takes is
/// a matter of `f32` and of the order it steps its axes in.
///
/// One step narrower than SUN-MAP-TESTS': an axis the sun has no part of (below `rcRcp`'s
/// 1e-7) is no tie, so a ray lying in one of its lattice planes (straight up from a point on a
/// cell's side face) is held. Neither march ever steps that axis: the walk keeps its start
/// cell's, and `rcSkip` says it does too ("along an axis the ray does not move on ... it keeps
/// `c`'s, as the walk does"). The old test excused every such ray.
fn grazes(p: [f32; 3], sun: [f32; 3]) -> bool {
    let (p, s) = (p.map(f64::from), sun.map(f64::from));
    let near = |v: f64| (v - v.round()).abs() < 2e-4;
    let moves = |a: usize| sun[a].abs() > 1e-7;
    let t_end = (f64::from(H) - p[1]) / s[1];
    (0..3).filter(|&a| moves(a)).any(|a| {
        let (x0, x1) = (p[a], p[a] + s[a] * t_end);
        (x0.min(x1).floor() as i64..=x0.max(x1).ceil() as i64).any(|k| {
            let t = (k as f64 - p[a]) / s[a];
            (-1e-9..=t_end).contains(&t) && (0..3).any(|b| b != a && moves(b) && near(p[b] + s[b] * t))
        })
    })
}

/// `rcSun(p, cell)` on the device for each ask, skipping empty bricks (`skip`) or walking every
/// cell. The core's source, unchanged, with a probe kernel after it that sets `SKIP` itself.
fn probe(rig: &Rig, c: &RenderCore, asks: &[Ask], skip: bool) -> Vec<f32> {
    let src = format!(
        "{}\n{}",
        core::source().unwrap(),
        r#"
@group(2) @binding(24) var<storage,read_write> skipProbeAsks: array<vec4<f32>>;
@compute @workgroup_size(64) fn skipProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    SKIP = SKIP_ON;
    let i = gid.x;
    if (i < arrayLength(&skipProbeAsks) / 2u) {
        let p = skipProbeAsks[2u * i].xyz;
        let cell = vec3<i32>(skipProbeAsks[2u * i + 1u].xyz);
        skipProbeAsks[2u * i] = vec4(rcSun(p, cell), 0.0, 0.0, 0.0);
    }
}"#
        .replace("SKIP_ON", if skip { "true" } else { "false" })
    );
    let rays: Vec<_> = asks.iter().map(|&(p, cell, _)| [p[0], p[1], p[2], 0.0, cell[0] as f32, cell[1] as f32, cell[2] as f32, 0.0]).collect();
    run_probe(rig, c, src, &rays)
}

/// Two vec4s per ray. The kernel replaces the first word with the transmitted light.
fn run_probe(rig: &Rig, c: &RenderCore, src: String, rays: &[[f32; 8]]) -> Vec<f32> {
    let p = rig.r.params();
    let constants = core::life::module_constants(&src, core::Specialization(core::CorePipelines::spec_of(&p)), p.wrap_z).unwrap();
    let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let gpu = &rig.gpu;
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
    let layout = core::layout(gpu, "skip probe", &[core::entry(24, core::storage_buffer(false), wgpu::ShaderStages::COMPUTE)]);
    let (world_layout, world) = rig.r.world_inputs().unwrap();
    let pipe = core::compute(gpu, "skip probe", &module, "skipProbe", &[Some(world_layout), Some(&c.cam_layout), Some(&layout)], &constants);
    let buf = gpu.buffer(&wgpu::BufferDescriptor {
        label: None,
        size: std::mem::size_of_val(rays) as u64,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buf, 0, bytemuck::cast_slice(rays));
    let group = core::group(gpu, "skip probe", &layout, &[(24, buf.as_entire_binding())]);
    let mut enc = gpu.encoder("skip probe");
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &c.cam_group, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.dispatch_workgroups((rays.len() as u32).div_ceil(64), 1, 1);
    }
    gpu.queue.submit([enc.finish()]);
    let back = read_words(gpu, &buf, buf.size()).unwrap();
    (0..rays.len()).map(|i| f32::from_bits(back[8 * i])).collect()
}

/// Run the actual plant leg of the traced sun without needing a ray-query device.
/// The rays specify the end distance and visible top directly, so the cut and
/// exact crossings stay independent of the camera, terrain and lighting.
#[test]
fn traced_plant_sun_counts_each_crossing_once_across_masks_and_seams() {
    let mut p = params();
    p.wrap_z = true;
    p.drape_cords.width_px = 1;
    let Some(mut rig) = rig_with_params(p) else { return };
    let mut s = Scene::empty();
    // The trunk and cord share bit 31 in opposite halves of one brick.
    // Only the trunk (20% grown) and heart (60% grown) take light.
    s.part(3, 7, 1, PART_TRUNK);
    s.part(3, 7, 2, PART_CROWN_HEART);
    s.part(3, 7, 3, PART_CROWN);
    s.part(3, 7, 4, PART_LOG);
    // Non-drape crowns at 8/15 transmission. The first-lap cell hash fractions
    // are 0.236 and 0.910. Hashing x = -1 would reverse both answers.
    for z in [19, 20] {
        s.cells[idx(W - 1, 7, z)] = VoxelTexel::pack(0, PART_CROWN, 0.0, true, 0.5, 0);
    }
    // At (9,5,9) the tie steps z, then y, then x. Stepping x before y
    // would either miss a blocker or hit the log.
    s.part(8, 4, 9, PART_TRUNK);
    s.part(8, 5, 9, PART_CROWN_HEART);
    s.part(9, 4, 9, PART_LOG);
    let cells = [(3, 7, 1, 0.2), (3, 7, 2, 0.6), (8, 4, 9, 0.2), (8, 5, 9, 0.6)];
    rig.r.set_emit_cells(&cells.map(|(x, y, z, size)| EmitCell {
        plant: Some(size), ..EmitCell::none(idx(x, y, z) as u32)
    }));
    rig.load_style(&s, VoxelStyle::default().with_role(crate::voxel::ROLE_DRAPE));
    let core = rig.core();
    let mesh = include_str!("../../../../shaders/mesh_rtx.wgsl");
    let plant = &mesh[mesh.find("fn mrPlantSun(").unwrap()..mesh.find("fn mrStopClass(").unwrap()];
    let src = [core::source().unwrap().as_str(), plant, r#"
@group(2) @binding(24) var<storage,read_write> rays: array<vec4<f32>>;
@compute @workgroup_size(64) fn skipProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x * 2u;
    if (i < arrayLength(&rays)) {
        setWorld();
        let p = rays[i];
        let d = rays[i + 1u];
        TOP = i32(d.w);
        rays[i].x = mrPlantSun(p.xyz, vec3<i32>(floor(p.xyz)), d.xyz, p.w);
    }
}
"#].join("\n");
    // Position and distance cap, direction and top (exclusive), expected share.
    let a = 1.0 / 3.0_f32.sqrt();
    let cases = [
        ([3.5, 7.5, 0.5, 0.49, 0., 0.,  1., 24.], 1.0, "before trunk"),
        ([3.5, 7.5, 0.5, 0.50, 0., 0.,  1., 24.], 0.8, "exactly at trunk"),
        ([3.5, 7.5, 3.5, 1.00, 0., 1.,  0., 24.], 1.0, "cord alone"),
        ([3.5, 7.5, 3.5, 1.00, 0., 0., -1., 24.], 0.4, "cord then heart"),
        ([3.5, 7.5, 0.5, 3.00, 0., 0.,  1., 24.], 0.32, "trunk times heart then cord"),
        ([3.5, 7.5, 0.5, 4.00, 0., 0.,  1., 24.], 0.0, "log in next brick"),
        ([2.5, 7.5, 0.5, 4.00, 0., 0.,  1., 24.], 1.0, "beside occupied column"),
        ([3.5, 7.5, 23.5, 3.,  0., 0.,  1., 24.], 0.32, "across z seam"),
        ([1.5, 7.5, 19.5, 2., -1., 0.,  0., 24.], 1.0, "open crown across x seam"),
        ([1.5, 7.5, 20.5, 2., -1., 0.,  0., 24.], 0.0, "closed crown across x seam"),
        ([8.5, 4.5, 8.5, 1.00, a, a, a, 5.], 0.8, "cut after first tied step"),
        ([8.5, 4.5, 8.5, 1.00, a, a, a, 6.], 0.32, "both tied steps"),
    ];
    let got = run_probe(&rig, &core, src, &cases.map(|(ray, _, _)| ray));
    rig.no_errors();
    for ((_, want, what), actual) in cases.into_iter().zip(got) {
        // Both sizes are exact steps of 1/125. Allow float rounding of the product.
        assert!((actual - want).abs() < 1e-6, "{what}: expected {want}, got {actual}");
    }
}

/// The sun `sun` (unit, toward it) from this frame on, and a core frame drawn so the core's
/// camera (its top: no slicer cut) is the one the probe reads.
fn set_sun(rig: &mut Rig, core: &mut RenderCore, sun: [f32; 3]) {
    let mut l = crate::weather::noon(&rig.r.params());
    l.sun = sun;
    rig.r.force_look_for_test(l);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    let view = CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 26.0).view(PIC);
    let _ = rig.shot(core, &view, plain());
}

/// **The march that skips empty bricks answers what a walk of every cell answers**, at every
/// ask whose ray passes no cell's edge, under six suns. See the module's notes.
#[test]
fn the_march_that_skips_empty_bricks_answers_what_a_walk_of_every_cell_answers() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let mut rig = leafy_rig(gpu);
    let scene = scene();
    load_leafy(&mut rig, &scene);
    rig.r.set_emit_cells(&fading());
    let mut core = rig.core();

    // The oracle by hand, under a sun straight up: nothing stands over the ask layer but the
    // y = 8 checkerboard and, over x 16..32, the y = 20 one.
    set_sun(&mut rig, &mut core, [0.0, 1.0, 0.0]);
    let (fx, fz) = (33..W).flat_map(|x| (0..D).map(move |z| (x, z))).find(|&(x, z)| (x + z) % 2 == 0 && plant_at(x, z) == Plant::Fading).unwrap();
    let hand: [(Ask, &str); 3] = [
        (([2.5, 7.5, 2.5], [2, 7, 2], "under rock"), "dark"),
        (([3.5, 7.5, 2.5], [3, 7, 2], "under a hole, open sky above"), "lit"),
        (([fx as f32 + 0.5, 7.5, fz as f32 + 0.5], [fx as i32, 7, fz as i32], "under a half-faded trunk, open sky above"), "part"),
    ];
    let asks: Vec<Ask> = hand.iter().map(|&(a, _)| a).collect();
    for skip in [false, true] {
        for (&((p, _, what), want), got) in hand.iter().zip(probe(&rig, &core, &asks, skip)) {
            let ok = match want {
                "dark" => got == 0.0,
                "lit" => got == 1.0,
                // Half faded: about half the sun through (the size is stored in 1/125ths).
                _ => (0.25..0.75).contains(&got),
            };
            assert!(ok, "hand-worked: an ask {what} at {p:?} (skip {skip}) should be {want}, got {got}");
        }
    }

    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / l)
    };
    let suns = [
        ("straight up", [0.0, 1.0, 0.0]),
        ("in the x-y plane", unit([0.8, 1.0, 0.0])),
        ("the diagonal", unit([1.0, 1.0, 1.0])),
        ("slanted from +x and +z", unit([0.62, 0.74, 0.25])),
        ("slanted from -x and -z", unit([-0.55, 0.70, -0.45])),
        ("low, 10 degrees, from -x and +z", unit([-0.925, 0.174, 0.337])),
    ];
    let figures = figure_asks();
    let faces = face_asks();
    let mut failures = Vec::new();
    // How many failures each sun and each kind of ask has, so a failure names where it sits.
    let mut tally: std::collections::BTreeMap<String, usize> = Default::default();
    let mut excused = Vec::new();
    let (mut held, mut asked) = (0usize, 0usize);
    let (mut dark, mut lit, mut part) = (0usize, 0usize, 0usize);
    for (name, sun) in suns {
        set_sun(&mut rig, &mut core, sun);
        let mut asks: Vec<Ask> = figures.iter().filter(|(_, n)| (0..3).map(|a| n[a] * sun[a]).sum::<f32>() > 0.0).map(|&(a, _)| a).collect();
        asks.extend_from_slice(&faces);
        let walked = probe(&rig, &core, &asks, false);
        let skipped = probe(&rig, &core, &asks, true);
        let mut held_here = 0;
        for ((&(p, cell, what), &walk), &skip) in asks.iter().zip(&walked).zip(&skipped) {
            assert!(walk.is_finite() && (0.0..=1.0).contains(&walk), "{name}: {what} {p:?} from {cell:?}: the walk answered {walk}");
            dark += usize::from(walk == 0.0);
            lit += usize::from(walk == 1.0);
            part += usize::from(walk > 0.0 && walk < 1.0);
            if grazes(p, sun) {
                if skip != walk {
                    excused.push(format!("{name}: {what} {p:?} from {cell:?}: walk {walk}, skip {skip}"));
                }
                continue;
            }
            held_here += 1;
            if skip != walk {
                failures.push(format!("{name}: {what} {p:?} from {cell:?}: the walk of every cell {walk}, skipping empty bricks {skip}"));
                *tally.entry(format!("{name}: {what}")).or_default() += 1;
            }
        }
        assert!(held_here * 2 > asks.len(), "fixture: under {name} the edge allowance excused most asks ({held_here} of {} held)", asks.len());
        held += held_here;
        asked += asks.len();
    }
    rig.no_errors();
    eprintln!("{held} of {asked} asks held under {} suns; the walk answered {dark} dark, {lit} lit, {part} part lit", suns.len());
    eprintln!(
        "asks whose ray passes a cell's edge where the skipping march differs from the walk (excused): {}: {:#?}",
        excused.len(),
        &excused[..excused.len().min(4)]
    );
    assert!(failures.is_empty(), "{} asks where skipping empty bricks changed the sun's answer ({tally:#?}): {:#?}", failures.len(), &failures[..failures.len().min(12)]);
    assert!(dark > 0 && lit > 0 && part > 0, "fixture: the walk never answered one of dark, lit, part lit");
}
