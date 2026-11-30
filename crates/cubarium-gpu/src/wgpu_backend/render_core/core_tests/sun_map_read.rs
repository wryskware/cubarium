//! SUN-MAP-READ: every sun ask reads the world sun map first (`rcore.wgsl` `rcSunMap`, read by
//! both `rcSun`s) and casts today's ray only where the map is unsure.
//!
//! The map itself is SUN-MAP-BUILD's; these tests do not wait for it. They fabricate one in
//! `rcExtra` by its header contract (`fine_sun.rs` `WORLD_HEADER`) from the march's own cell
//! rules (`rcCaster`, which `rcSun` walks): each texel's depth is where the line through its
//! centre, walked from the sun-side plane, first enters a whole caster. Everything that knows
//! the header's layout on this side is [`Head`] (and the `sm*` accessors in `rcore.wgsl`), so
//! joining the build means replacing [`Head`] and [`Fab`] with its `Window` and `SunMap`.
//!
//! Oracles: the switch-off picture of the same view (the reader must not change it beyond the
//! few pixels the hardware-sun tests already allow, 10), and the counters' own bookkeeping
//! (every mesh-pass sun ask is put to the map while it is on). A map that is unsure everywhere
//! must draw the switch-off picture byte for byte (the cast is today's ray), and one that says
//! lit everywhere must lose the shadows (the reader uses what the map says).
//!
//! GPU only; skips without an adapter. The hardware sun's case needs `--features rtx` and a
//! device with ray queries.
#![forbid(unsafe_code)]

use std::cell::Cell;

use super::mesh_glyphs::{mesh_shot, stamp};
use super::*;
use crate::wgpu_backend::render_core::{MESH_4X, SunPath, WorkCounts, fine_sun::FineSun};

thread_local! {
    /// Words of room [`make_room`] gives the next core's `rcExtra` past the fine sun's.
    static ROOM: Cell<u64> = const { Cell::new(0) };
}

/// `RenderCore::new`'s test hook: a core made while [`ROOM`] is set gets an `rcExtra` that
/// long past its own words (before any pass binds it), for a fabricated map.
pub(crate) fn make_room(gpu: &Gpu, sun: &mut FineSun) {
    let words = ROOM.with(Cell::get);
    if words == 0 {
        return;
    }
    let size = sun.buffer.size() + words * 4;
    sun.buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core fine sun and a fabricated world sun map"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
}

type V = [f32; 3];
fn vdot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn vcross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn vunit(v: V) -> V {
    let l = vdot(v, v).sqrt();
    v.map(|x| x / l)
}

/// The world sun map's header as `rcore.wgsl`'s `sm*` accessors read it, words 24..44 of
/// `rcExtra` (SUN-MAP-BUILD's `Window::words` for bank 0 writes the same).
#[derive(Clone, Copy, Debug)]
struct Head {
    side: u32,
    /// The word the depths start at: the fade bits follow them, then the valid bits.
    depths: u32,
    sun: V,
    u: V,
    v: V,
    origin: V,
    /// Texels a voxel along U and V.
    pitch: f32,
    /// Voxels a depth unit.
    unit: f32,
    top: u32,
}

impl Head {
    const AT: u64 = 24;
    const WORDS: usize = 21;

    fn texels(&self) -> u32 {
        self.side * self.side
    }
    fn fade(&self) -> u32 {
        self.depths + self.texels() / 2
    }
    fn valid(&self) -> u32 {
        self.fade() + self.texels() / 32
    }
    fn valid_words(&self) -> u32 {
        (self.texels() / (32 * 32)).div_ceil(32)
    }
    /// The words the map takes past `depths`.
    fn room(side: u32) -> u64 {
        let n = u64::from(side) * u64::from(side);
        n / 2 + n / 32 + (n / 1024).div_ceil(32)
    }

    fn words(&self, on: bool) -> [u32; Self::WORDS] {
        let mut h = [0u32; Self::WORDS];
        h[0] = u32::from(on);
        h[1] = self.side;
        h[2] = self.side;
        h[3] = self.depths;
        for (i, a) in [self.sun, self.u, self.v, self.origin].into_iter().enumerate() {
            for k in 0..3 {
                h[4 + 3 * i + k] = a[k].to_bits();
            }
        }
        h[16] = self.pitch.to_bits();
        h[17] = self.unit.to_bits();
        h[18] = self.fade();
        h[19] = self.valid();
        h[20] = self.top;
        h
    }

    /// A window over the world's box `lo..hi` (unwrapped coordinates) for the unit sun `sun`,
    /// `side` texels square at the finest power-of-two pitch up to 16 texels a voxel that
    /// holds the box, its plane a voxel above the box's highest point toward the sun.
    fn fit(sun: V, lo: V, hi: V, side: u32, top: u32, depths: u32) -> Head {
        let sun = vunit(sun);
        let u = vunit(vcross(sun, [0.0, 1.0, 0.0]));
        let v = vcross(sun, u);
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for i in 0..8 {
            let p = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
            for (k, axis) in [u, v, sun].into_iter().enumerate() {
                min[k] = min[k].min(vdot(p, axis));
                max[k] = max[k].max(vdot(p, axis));
            }
        }
        let span = (max[0] - min[0]).max(max[1] - min[1]) + 2.0;
        let pitch = (side as f32 / span).log2().floor().exp2().min(16.0);
        assert!(pitch >= 1.0, "fixture: a {side} map cannot hold the box at a texel a voxel");
        let far = max[2] + 1.0;
        let origin = std::array::from_fn(|k| (min[0] - 1.0) * u[k] + (min[1] - 1.0) * v[k] + far * sun[k]);
        let unit = (far - min[2] + 2.0) / 65534.0;
        Head { side, depths, sun, u, v, origin, pitch, unit, top }
    }
}

/// The fabricator: `rcCaster`'s rules along each texel's line.
const FABRICATE: &str = r#"
@group(1) @binding(24) var<storage, read> fabHead: array<u32>;

fn fabVec(i: u32) -> vec3<f32> {
    return bitcast<vec3<f32>>(vec3(fabHead[i], fabHead[i + 1u], fabHead[i + 2u]));
}

// The first whole caster's depth (units; 65535 none) on the line through map texel `q`, and
// at bit 16 whether a cell letting part of the sun through lies on it: `rcCaster` cell by cell
// from the shown top down, each crossing taken from the cell's own faces (no running sums).
fn fabLine(q: vec2<u32>) -> u32 {
    let k = bitcast<f32>(fabHead[16]);
    let unit = bitcast<f32>(fabHead[17]);
    let top = i32(fabHead[20]);
    let uv = (vec2<f32>(q) + 0.5) / k;
    let o = fabVec(13u) + uv.x * fabVec(7u) + uv.y * fabVec(10u);
    let d = -fabVec(4u);
    let st = select(vec3(-1), vec3(1), d > vec3(0.0));
    var t = (f32(top) - o.y) / d.y;
    let start = o + d * t;
    // Walking toward minus, a point on a boundary lies in the lower cell.
    var c = select(vec3<i32>(floor(start)), vec3<i32>(ceil(start)) - vec3(1), d < vec3(0.0));
    c.y = top - 1;
    var depth = 65535u;
    var fade = 0u;
    for (var i = 0; i < 4096 && c.y >= 0; i++) {
        var a = 0.0;
        if (!offZ(c.z)) { a = rcCaster(c); }
        if (a >= 1.0 && depth == 65535u) { depth = u32(clamp(round(t / unit), 0.0, 65534.0)); }
        if (a > 0.0 && a < 1.0) { fade = 1u; }
        let far = vec3<f32>(c + select(vec3(0), vec3(1), st > vec3(0)));
        var nx = 1e30;
        var ny = 1e30;
        var nz = 1e30;
        if (d.x != 0.0) { nx = (far.x - o.x) / d.x; }
        if (d.y != 0.0) { ny = (far.y - o.y) / d.y; }
        if (d.z != 0.0) { nz = (far.z - o.z) / d.z; }
        if (nx <= ny && nx <= nz) {
            t = nx; c.x += st.x;
        } else if (ny <= nz) {
            t = ny; c.y += st.y;
        } else {
            t = nz; c.z += st.z;
        }
    }
    return depth | (fade << 16u);
}

// One thread a run of 32 texels of a row: its 16 depth words and its fade word.
@compute @workgroup_size(64)
fn smFabricate(@builtin(global_invocation_id) gid: vec3<u32>) {
    setWorld();
    let w = fabHead[1];
    let runs = w / 32u;
    if (gid.x >= runs * fabHead[2]) { return; }
    let y = gid.x / runs;
    let x0 = (gid.x % runs) * 32u;
    var flags = 0u;
    var low = 0u;
    for (var i = 0u; i < 32u; i++) {
        let r = fabLine(vec2(x0 + i, y));
        flags |= (r >> 16u) << i;
        let depth = r & 0xFFFFu;
        if ((i & 1u) == 0u) {
            low = depth;
        } else {
            rcExtra[fabHead[3] + (y * w + x0 + i) / 2u] = low | (depth << 16u);
        }
    }
    rcExtra[fabHead[18] + (y * w + x0) / 32u] = flags;
}
"#;

const SIDE: u32 = 2048;

/// A fabricated map in a core's `rcExtra` (made with [`ROOM`] set: [`core_with_room`]).
struct Fab {
    head: Head,
}

impl Fab {
    /// Fabricate the map of `rig`'s world as it stands under its sun, every tile valid, over
    /// the box the views see (half a lap either side in x and z), and switch it on.
    fn build(rig: &Rig, core: &RenderCore) -> Fab {
        let p = rig.r.params();
        let base = (core.fine_sun.buffer.size() / 4 - Head::room(SIDE)) as u32;
        let (w, h, d) = (p.width as f32, p.height as f32, p.depth as f32);
        let head = Head::fit(rig.r.sun_direction(), [-0.5 * w, 0.0, -0.5 * d], [1.5 * w, h, 1.5 * d], SIDE, p.height, base);
        let gpu = &rig.gpu;
        let src = super::super::source().unwrap().replace("var<storage, read> rcExtra:", "var<storage, read_write> rcExtra:") + FABRICATE;
        let constants = super::super::life::module_constants(&src, crate::wgpu_backend::shader::Specialization(super::super::CorePipelines::spec_of(&p)), p.wrap_z).unwrap();
        let constants: Vec<_> = constants.iter().map(|(s, v)| (s.as_str(), *v)).collect();
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fabricated world sun map"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::super::layout(gpu, "fabricated world sun map", &[super::super::entry(10, super::super::storage_buffer(false), cs), super::super::entry(24, super::super::storage_buffer(true), cs)]);
        let (world_layout, world_group) = rig.r.world_inputs().expect("a walk frame drawn");
        let pipe = super::super::compute(gpu, "fabricated world sun map", &module, "smFabricate", &[Some(world_layout), Some(&layout)], &constants);
        let words = gpu.buffer(&wgpu::BufferDescriptor { label: Some("fabricated map header"), size: (Head::WORDS * 4) as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        gpu.queue.write_buffer(&words, 0, bytemuck::cast_slice(&head.words(true)));
        let group = super::super::group(gpu, "fabricated world sun map", &layout, &[(10, core.fine_sun.buffer.as_entire_binding()), (24, words.as_entire_binding())]);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, world_group, &[0]);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups((SIDE / 32 * SIDE).div_ceil(64), 1, 1);
        }
        gpu.queue.submit([encoder.finish()]);
        let fab = Fab { head };
        fab.valid(rig, core, true);
        fab.switch(rig, core, true);
        fab
    }

    fn words(&self, rig: &Rig, core: &RenderCore, at: u32, words: &[u32]) {
        rig.gpu.queue.write_buffer(&core.fine_sun.buffer, u64::from(at) * 4, bytemuck::cast_slice(words));
    }
    /// Every tile valid, or none.
    fn valid(&self, rig: &Rig, core: &RenderCore, on: bool) {
        self.words(rig, core, self.head.valid(), &vec![if on { u32::MAX } else { 0 }; self.head.valid_words() as usize]);
    }
    /// The header written, the map on or off (before each frame: the fine sun writes its own
    /// header only when it changes, which a still fixture's does not after its first frame;
    /// a map so overwritten answers nothing, which the counters show).
    fn switch(&self, rig: &Rig, core: &RenderCore, on: bool) {
        self.head_as(rig, core, self.head, on);
    }
    fn head_as(&self, rig: &Rig, core: &RenderCore, head: Head, on: bool) {
        rig.gpu.queue.write_buffer(&core.fine_sun.buffer, Head::AT * 4, bytemuck::cast_slice(&head.words(on)));
    }
}

/// A core whose `rcExtra` has room for a [`SIDE`] map.
fn core_with_room(rig: &Rig) -> RenderCore {
    ROOM.with(|r| r.set(Head::room(SIDE)));
    let core = rig.core();
    ROOM.with(|r| r.set(0));
    core
}

/// The floor with what stops the sun (RENDER-TESTS-A's `hw_sun.rs` fixture, the same cells):
/// a canopy of crown cells whose hash lets some sun through, crowns on the floor, a trunk, a
/// log, interim animals (one soft-marked), a run of crown hearts across a chunk border, trunks
/// across the ring's seam, a sprout and terrain pillars.
fn stoppers() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 18..23 {
        for z in 9..14 {
            stamp(&mut s, x, 7, z, PART_CROWN, (x + 2 * z) as u8 % 4, 0.5);
        }
    }
    for (x, z) in [(10, 6), (11, 6), (10, 7)] {
        stamp(&mut s, x, 2, z, PART_CROWN, 1, 0.5);
    }
    for y in 2..7 {
        stamp(&mut s, 20, y, 11, PART_TRUNK, 0, 0.0);
    }
    for x in 26..29 {
        stamp(&mut s, x, 2, 15, PART_LOG, 0, 0.0);
    }
    stamp(&mut s, 30, 2, 8, PART_ANIMAL_INTERIM, 3, 0.0);
    stamp(&mut s, 31, 2, 8, PART_ANIMAL_INTERIM, 0, 0.2);
    for x in 14..18 {
        stamp(&mut s, x, 4, 16, PART_CROWN_HEART, 0, 0.0);
    }
    for x in [38, 39, 0, 1] {
        stamp(&mut s, x, 3, 18, PART_TRUNK, 0, 0.0);
    }
    stamp(&mut s, 24, 2, 9, PART_SPROUT, 0, 0.0);
    for y in 2..6 {
        s.solid(6, y, 14, 2);
        s.solid(33, y, 4, 3);
    }
    s
}

/// `hw_sun.rs`'s views of the stoppers.
fn views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("canopy, perspective", CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC)),
        ("canopy, straight down", CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 16.0).view(PIC)),
        ("crowns on the floor", CoreCamera::perspective([10.5, 2.5, 6.5], 200.0, 40.0, 40.0, 8.0).view(PIC)),
        ("animals and log", CoreCamera::orthographic([29.0, 2.0, 11.0], 330.0, 35.0, 12.0).view(PIC)),
        ("chunk border and seam", CoreCamera::perspective([8.0, 3.0, 17.0], 160.0, 30.0, 40.0, 28.0).view(PIC)),
    ]
}

fn mesh(sun: SunPath) -> CoreLook {
    CoreLook { primary: MESH_4X, sun, life: false, water: false, aa: Antialias::None, ..CoreLook::default() }
}

fn differing(a: &Shot, b: &Shot) -> usize {
    (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count()
}

/// The pixels the hardware-sun tests allow a sun path to differ from the march by.
const ALLOWED: usize = 10;

/// The map's own bookkeeping, checked on every counted frame with it on: each shade-pass sun
/// ask (`rcLit`'s) is put to the map, and the extra pass's asks lie between its full shades'
/// suns and those plus its probes (a probe asks only for a face turned to the sun). Where a
/// fine model's shadow already darkens a point wholly (`fine`), `rcSun` answers before the map
/// is asked, so the asks may fall short of the suns.
fn check_asks(c: &WorkCounts, what: &str, fine: bool) -> (u32, u32) {
    let r = c.sun_map_read;
    let suns = c.extra_suns + c.probes;
    if fine {
        assert!(r.shade_asks <= c.shade_suns && r.extra_asks <= suns, "{what}: asks {r:?} past {} shade suns or {suns} extra", c.shade_suns);
    } else {
        assert_eq!(r.shade_asks, c.shade_suns, "{what}: shade asks put to the map ({r:?}, {} suns)", c.shade_suns);
        assert!(r.extra_asks >= c.extra_suns && r.extra_asks <= suns, "{what}: extra asks {r:?} against {} suns and {} probes", c.extra_suns, c.probes);
    }
    assert!(r.shade_mapped <= r.shade_asks && r.extra_mapped <= r.extra_asks, "{what}: {r:?}");
    (r.shade_asks + r.extra_asks, r.shade_mapped + r.extra_mapped)
}

/// The stoppers' views under `look`: switch off, then on. Each view's on picture differs from
/// its off picture at no more than [`ALLOWED`] pixels, and over the views the map answers at
/// least nine asks in ten. Returns (asks, answered).
fn off_and_on(rig: &mut Rig, core: &mut RenderCore, scene: &Scene, look: CoreLook) -> (u32, u32) {
    core.set_counting(&rig.gpu, true);
    let mut offs = Vec::new();
    for (_, view) in views() {
        offs.push(mesh_shot(rig, core, scene, &view, look));
        assert_eq!(core.work_counts(&rig.gpu).unwrap().sun_map_read, Default::default(), "the map off, asks counted");
    }
    let fab = Fab::build(rig, core);
    let (mut asks, mut mapped, mut rows) = (0, 0, Vec::new());
    for ((what, view), off) in views().into_iter().zip(&offs) {
        fab.switch(rig, core, true);
        let on = mesh_shot(rig, core, scene, &view, look);
        let (a, m) = check_asks(&core.work_counts(&rig.gpu).unwrap(), what, false);
        asks += a;
        mapped += m;
        rows.push((what, differing(&on, off), a, m));
    }
    let bad: Vec<_> = rows.iter().filter(|r| r.1 > ALLOWED).collect();
    assert!(bad.is_empty(), "views where the map's picture differs from the march's at over {ALLOWED} pixels: {bad:?} (all, (view, pixels, asks, answered): {rows:?})");
    assert!(asks > 0 && mapped * 10 >= asks * 9, "the map answered {mapped} of {asks} sun asks (rows {rows:?})");
    eprintln!("sun asks answered by the map: {mapped} of {asks} ({rows:?})");
    fab.switch(rig, core, false);
    rig.no_errors();
    (asks, mapped)
}

/// **With the map on, the march's picture, and nine sun asks in ten answered by the map.**
/// The mesh primary at 4x with the march on the stoppers' world, each of `hw_sun.rs`'s views.
/// Rejects a reader that misplaces the map's texels or depths (shadows moved or lost), that
/// answers where the four texels disagree or the line crosses a part-way cell (notched edges,
/// a crown's hash shadow wrong), or that casts for nearly everything (no saving).
#[test]
fn with_the_map_on_the_march_draws_its_picture_and_the_map_answers_most_asks() {
    let Some(mut rig) = rig() else { return };
    let scene = stoppers();
    rig.load(&scene);
    let mut core = core_with_room(&rig);
    off_and_on(&mut rig, &mut core, &scene, mesh(SunPath::March));
}

/// **A map that is unsure everywhere draws the switch-off picture byte for byte** (each ask
/// casts today's ray along the map's sun, the renderer's): every tile invalid; every texel's
/// line crossing a part-way cell; built under another shown top. None answers an ask, yet each
/// ask is put to it. And **one that says lit everywhere loses the shadows**: the reader takes
/// what the map says. On the mesh primary (counted) and the ray primary.
#[test]
fn an_unsure_map_draws_the_switch_off_picture_and_a_lit_one_loses_the_shadows() {
    let Some(mut rig) = rig() else { return };
    let scene = stoppers();
    rig.load(&scene);
    for (primary, look) in [("mesh", mesh(SunPath::March)), ("ray", CoreLook { life: false, water: false, aa: Antialias::None, ..CoreLook::default() })] {
        let mut core = core_with_room(&rig);
        core.set_counting(&rig.gpu, true);
        let counted = primary == "mesh";
        let (_, view) = &views()[1];
        let shot = |rig: &Rig, core: &mut RenderCore| if counted { mesh_shot(rig, core, &scene, view, look) } else { rig.shot(core, view, look) };
        let off = shot(&rig, &mut core);
        let fab = Fab::build(&rig, &core);
        let n = fab.head.texels();
        for case in ["no tile valid", "every line fading", "another shown top"] {
            let mut head = fab.head;
            match case {
                "no tile valid" => fab.valid(&rig, &core, false),
                "every line fading" => fab.words(&rig, &core, fab.head.fade(), &vec![u32::MAX; (n / 32) as usize]),
                _ => head.top -= 1,
            }
            fab.head_as(&rig, &core, head, true);
            let on = shot(&rig, &mut core);
            assert_eq!(differing(&on, &off), 0, "{primary}, {case}: the unsure map's picture differs from the switch-off one");
            if counted {
                let c = core.work_counts(&rig.gpu).unwrap();
                let (asks, mapped) = check_asks(&c, case, false);
                assert!(asks > 0 && mapped == 0, "{primary}, {case}: {mapped} of {asks} asks answered");
            }
            // Back to a sure map for the next case.
            fab.valid(&rig, &core, true);
            Fab::build(&rig, &core);
        }
        // Lit everywhere: every depth a miss.
        fab.words(&rig, &core, fab.head.depths, &vec![u32::MAX; (n / 2) as usize]);
        fab.switch(&rig, &core, true);
        let lit = shot(&rig, &mut core);
        let lost = differing(&lit, &off);
        assert!(lost >= 50, "{primary}: a map that says lit everywhere changes only {lost} pixels: the reader ignores it");
        rig.no_errors();
    }
}

/// **The fine models' shadow still multiplies in first.** A 2 x 8 x 2 building (a fine model)
/// and a terrain pillar on the floor; under the ray primary and the app's mesh: with the map
/// on, the picture is the switch-off one within [`ALLOWED`] pixels, the building's shadow
/// still lands (the floor darkens where it falls, against the same map with no building), and
/// the pillar's terrain shadow too.
#[test]
fn the_fine_models_shadow_multiplies_in_first_with_the_map_on() {
    use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
    use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};
    let Some(mut rig) = rig() else { return };
    let mut scene = Scene::empty().floor();
    for y in 2..9 {
        scene.solid(22, y, 10, 2);
    }
    rig.load(&scene);
    let n = 4;
    let cells = (0..2 * n).flat_map(move |x| (0..8 * n).flat_map(move |y| (0..2 * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    let tall = Model::build(
        &ModelSpec { name: "tall".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.8, 0.8], emit: None }],
    )
    .unwrap();
    let box_at = vec![FineInstance { key: 1, model: 0, place: FinePlace::Building { pos: [13.0, 2.0, 9.0], heading: std::f32::consts::FRAC_PI_2 } }];
    let now = LodLook { fade_s: 0.0, ..LodLook::default() };
    let view = CoreCamera::orthographic([16.0, 2.0, 12.0], 0.0, PITCH_MAX, 24.0).view(PIC);
    for (primary, look) in [("ray", CoreLook::default()), ("app mesh", CoreLook::app())] {
        let mut core = core_with_room(&rig);
        core.set_counting(&rig.gpu, true);
        let mesh = matches!(look.primary, Primary::Mesh { .. });
        let shot = |rig: &Rig, core: &mut RenderCore| if mesh { mesh_shot(rig, core, &scene, &view, look) } else { rig.shot(core, &view, look) };
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![tall.clone()], ..Default::default() })).unwrap();
        core.set_fine_instances(box_at.clone(), now, Some(0));
        let off = shot(&rig, &mut core);
        let fab = Fab::build(&rig, &core);
        let on = shot(&rig, &mut core);
        let d = differing(&on, &off);
        assert!(d <= ALLOWED, "{primary}: with the map on the picture differs from off at {d} pixels");
        if mesh {
            let (asks, mapped) = check_asks(&core.work_counts(&rig.gpu).unwrap(), primary, true);
            assert!(asks > 0 && mapped * 10 >= asks * 9, "{primary}: the map answered {mapped} of {asks}");
        }
        // The fine sun writes its whole header again for the change (the map's words with it):
        // a frame for that, then the map's header again.
        core.set_fine_instances(vec![], now, Some(0));
        let _ = shot(&rig, &mut core);
        fab.switch(&rig, &core, true);
        let bare = shot(&rig, &mut core);
        let shaded = (0..on.surface.len()).filter(|&p| on.surface[p] == bare.surface[p] && step(&on.rgba, &bare.rgba, p) > 4).count();
        assert!(shaded >= 20, "{primary}: with the map on the building shades only {shaded} pixels of what shows in both");
        // The pillar's shadow: a map that says lit everywhere changes the floor.
        fab.words(&rig, &core, fab.head.depths, &vec![u32::MAX; (fab.head.texels() / 2) as usize]);
        fab.switch(&rig, &core, true);
        let lit = shot(&rig, &mut core);
        assert!(differing(&lit, &bare) >= 20, "{primary}: fixture: the pillar casts nothing the map answers");
        rig.no_errors();
    }
}

/// The hardware sun (`mesh_rtx.wgsl`'s `rcSun`) reads the map as the march's does.
#[cfg(feature = "rtx")]
mod traced {
    use super::super::mesh_glyphs::{leafy_rig, load_leafy};
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;

    /// **Under the hardware sun, with the map on, its picture, and nine asks in ten answered.**
    /// `hw_sun.rs`'s stoppers on leaf cutouts, the hardware sun handed in. Rejects a hardware
    /// `rcSun` that skips the map, or casts its unsure rays along another sun.
    #[test]
    fn with_the_map_on_the_hardware_sun_draws_its_picture_and_the_map_answers_most_asks() {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }
        let scene = stoppers();
        let mut rig = leafy_rig(gpu);
        load_leafy(&mut rig, &scene);
        let mut core = core_with_room(&rig);
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        for sun in [SunPath::Hardware, SunPath::HardwarePlantMarch] {
            off_and_on(&mut rig, &mut core, &scene, mesh(sun));
            assert!(core.hardware_sun_drawn(), "{sun:?}: the frame did not trace");
        }
    }
}
