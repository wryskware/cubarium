//! For a vertical sun every map line in a column has the column's exact rcSun answer.
//! Cast the existing upward ray from each cell centre to locate the first whole blocker.
use super::super::{self as core, fine_sun, sun_map};
use super::*;
use crate::wgpu_backend::life_feed::read_words;

fn reference(rig: &Rig, c: &RenderCore) -> Vec<u32> {
    let src = format!(
        "{}\n{}",
        core::source().unwrap(),
        r#"
@group(2) @binding(24) var<storage,read_write> column: array<u32>;
@compute @workgroup_size(1) fn verticalOracle(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    var height = 0u;
    var fade = 0u;
    for (var y = TOP-1; y >= 0; y--) {
        let cell = vec3(i32(gid.x),y,i32(gid.y));
        let light = rcSun(vec3<f32>(cell)+vec3(0.5),cell);
        if (light < 1.0 && light > 0.0) { fade = 1u; }
        if (light == 0.0) { height = u32(y+1); break; }
    }
    column[gid.x + u32(W)*gid.y] = height | (fade << 16u);
}"#
    );
    let p = rig.r.params();
    let constants =
        core::life::module_constants(&src, core::Specialization(core::CorePipelines::spec_of(&p)), p.wrap_z).unwrap();
    let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let gpu = &rig.gpu;
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let layout = core::layout(
        gpu,
        "reference sun columns",
        &[core::entry(
            24,
            core::storage_buffer(false),
            wgpu::ShaderStages::COMPUTE,
        )],
    );
    let (world_layout, world) = rig.r.world_inputs().unwrap();
    let pipe = core::compute(
        gpu,
        "reference vertical sun",
        &module,
        "verticalOracle",
        &[Some(world_layout), Some(&c.cam_layout), Some(&layout)],
        &constants,
    );
    let buf = gpu.buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(W * D) * 4,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let group = core::group(gpu, "reference", &layout, &[(24, buf.as_entire_binding())]);
    let mut enc = gpu.encoder("reference");
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &c.cam_group, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.dispatch_workgroups(W, D, 1);
    }
    gpu.queue.submit([enc.finish()]);
    read_words(gpu, &buf, buf.size()).unwrap()
}

fn compare(rig: &Rig, c: &RenderCore, expected_top: u32) -> (usize, usize) {
    let oracle = reference(rig, c);
    let buf = &c.fine_sun.buffer;
    let words = read_words(&rig.gpu, buf, buf.size()).unwrap();
    let h = &words[fine_sun::WORLD_HEADER..];
    assert_eq!(h[0], 1);
    assert!(oracle.iter().all(|&answer| (answer & 65535) <= expected_top));
    let (width, height) = (h[1], h[2]);
    let f = |i: usize| f32::from_bits(h[i]);
    let (mut flags, mut seam) = (0, 0);
    for y in 0..height {
        for x in 0..width {
            let pixel = x + y * width;
            let tile = x / 32 + (y / 32) * (width / 32);
            assert_ne!(words[(h[19] + tile / 32) as usize] & (1 << (tile % 32)), 0);
            let a = (x as f32 + 0.5) / f(16);
            let b = (y as f32 + 0.5) / f(16);
            let cx = (f(13) + a * f(7) + b * f(10)).floor() as i32;
            let cz = (f(15) + a * f(9) + b * f(12)).floor() as i32;
            let column = if (0..D as i32).contains(&cz) {
                if !(0..W as i32).contains(&cx) {
                    seam += 1;
                }
                oracle[(cx.rem_euclid(W as i32) + cz * W as i32) as usize]
            } else {
                0
            };
            let high = column & 65535;
            let expected = if high == 0 {
                65535
            } else {
                ((f(14) - high as f32) / f(17)).round() as u32
            };
            let depth = (words[(h[3] + pixel / 2) as usize] >> ((pixel % 2) * 16)) & 65535;
            assert!(
                depth.abs_diff(expected) <= 1,
                "pixel ({x},{y}) cell ({cx},{cz}) depth {depth} oracle {expected}"
            );
            let flag = (words[(h[18] + pixel / 32) as usize] >> (pixel % 32)) & 1;
            assert_eq!(flag, column >> 16, "fade at ({cx},{cz})");
            flags += flag as usize;
        }
    }
    (flags, seam)
}

// The prototype's centre ray and sun-side plane, with an analytic ray/box
// intersection. The pillar crosses the x seam and the strip ends remain open.
fn compare_slanted_pillar(rig: &Rig, c: &RenderCore) {
    let buf = &c.fine_sun.buffer;
    let words = read_words(&rig.gpu, buf, buf.size()).unwrap();
    let h = &words[fine_sun::WORLD_HEADER..];
    let f = |i: usize| f32::from_bits(h[i]) as f64;
    let width = h[1];
    let direction = [-f(4), -f(5), -f(6)];
    let mut hits = 0;
    for y in 0..h[2] {
        for x in 0..width {
            let a = (x as f64 + 0.5) / f(16);
            let b = (y as f64 + 0.5) / f(16);
            let o: [f64; 3] = std::array::from_fn(|i| f(13 + i) + a * f(7 + i) + b * f(10 + i));
            let x_at = |level| o[0] + direction[0] * (level - o[1]) / direction[1];
            let (x0, x1): (f64, f64) = (x_at(2.), x_at(7.));
            let mut first = f64::INFINITY;
            for lap in (x0.min(x1) / f64::from(W)).floor() as i32 - 1..=(x0.max(x1) / f64::from(W)).ceil() as i32 + 1 {
                let shift = f64::from(lap) * f64::from(W);
                let bounds = [[shift - 1., shift + 2.], [2., 7.], [3., 6.]];
                let mut enter = 0.0_f64;
                let mut exit = f64::INFINITY;
                for i in 0..3 {
                    let t0 = (bounds[i][0] - o[i]) / direction[i];
                    let t1 = (bounds[i][1] - o[i]) / direction[i];
                    enter = enter.max(t0.min(t1));
                    exit = exit.min(t0.max(t1));
                }
                if enter < exit {
                    first = first.min(enter);
                }
            }
            let expected = if first.is_finite() {
                hits += 1;
                (first / f(17)).round() as u32
            } else {
                65535
            };
            let pixel = y * width + x;
            let got = (words[(h[3] + pixel / 2) as usize] >> (16 * (pixel % 2))) & 65535;
            assert!(
                got.abs_diff(expected) <= 1,
                "slanted ray ({x},{y}): {got}, analytic {expected}"
            );
        }
    }
    assert!(hits > 0 && hits < width * h[2]);
}

#[test]
fn world_sun_depth_matches_the_march_after_a_dig_plant_fade_and_cut() {
    let gpu = Gpu::open().expect("a device for the explicit sun map test");
    let mut rig = super::mesh_glyphs::leafy_rig(gpu);
    let mut scene = super::hw_sun::stoppers();
    super::mesh_glyphs::load_leafy(&mut rig, &scene);
    let mut c = rig.core();
    let view = CoreCamera::orthographic([0., 4., 12.], 0., 90., 28.).view(PIC);
    let look = CoreLook {
        sun_map: true,
        life: false,
        water: false,
        ..Default::default()
    };
    let vertical = |rig: &mut Rig| {
        let mut l = crate::weather::noon(&rig.r.params());
        l.sun = [0., 1., 0.];
        rig.r.force_look_for_test(l);
        rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    };
    vertical(&mut rig);
    let draw = |c: &mut RenderCore, rig: &Rig, v: &CoreView| {
        c.render(&rig.gpu, &rig.r, v, look, PIC).unwrap();
    };
    let bytes = c.fine_sun_bytes();
    draw(&mut c, &rig, &view);
    // Fixture map at most four dispatch budgets. Render the same fixed view.
    for _ in 0..3 {
        draw(&mut c, &rig, &view);
    }
    assert!(compare(&rig, &c, H).1 > 0);
    scene.cells[idx(6, 5, 14)] = Default::default();
    super::mesh_glyphs::load_leafy(&mut rig, &scene);
    vertical(&mut rig);
    c.update_tiles(&rig.gpu, &[TileBox { x: 6..7, z: 14..15 }]).unwrap();
    draw(&mut c, &rig, &view);
    let n = c.sun_map.as_ref().unwrap().counts.terrain;
    assert!(n.tiles > 0 && n.texels < sun_map::SunMap::side(&rig.r.params()).pow(2));
    compare(&rig, &c, H);

    super::mesh_glyphs::stamp(&mut scene, 3, 6, 11, PART_TRUNK, 0, 0.0);
    super::mesh_glyphs::load_leafy(&mut rig, &scene);
    let mut fading = crate::voxel::EmitCell::none(idx(3, 6, 11) as u32);
    fading.plant = Some(0.5);
    rig.r.set_emit_cells(&[fading]);
    vertical(&mut rig);
    c.update_tiles_with(&rig.gpu, &[TileBox { x: 3..4, z: 11..12 }], core::TerrainChange::None)
        .unwrap();
    draw(&mut c, &rig, &view);
    assert!(c.sun_map.as_ref().unwrap().counts.plant.tiles > 0);
    assert!(compare(&rig, &c, H).0 > 0);

    let cut = CoreView { slice: Some(3), ..view };
    for _ in 0..4 {
        draw(&mut c, &rig, &cut);
    }
    assert_eq!(compare(&rig, &c, cut.visible_top(H) as u32).0, 0);
    let mut pillar = Scene::empty();
    for x in [W - 1, 0, 1] {
        for y in 2..7 {
            for z in 3..6 {
                pillar.solid(x, y, z, 1);
            }
        }
    }
    super::mesh_glyphs::load_leafy(&mut rig, &pillar);
    c.rebuild_bricks(&rig.gpu).unwrap();
    for _ in 0..4 {
        draw(&mut c, &rig, &view);
    }
    compare_slanted_pillar(&rig, &c);
    c.render(&rig.gpu, &rig.r, &view, CoreLook::default(), PIC).unwrap();
    assert!(c.sun_map.is_none());
    assert_eq!(c.fine_sun_bytes(), bytes);
    rig.no_errors();
}
