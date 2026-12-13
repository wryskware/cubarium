//! DRONE-THIRD, independent pass: the face image as a viewer sees it on the drawn drone.
//!
//! Orientation is checked through the renderer's own conventions, not the mapping's: a glass
//! voxel's model-frame middle is placed in the world as the fine pass places a `Posed`
//! instance (`render_core/fine.rs`: model x -> forward `[sin h, 0, cos h]`, y -> up,
//! z -> `cross(forward, up)`), and projected by a camera standing in front of the drone and
//! looking at it (`CoreView::project`, pixel y down). The face's top-left pixel must land on
//! the glass voxel that is upper-left on that viewer's screen, and the image's rows and
//! columns must run the way the screen's do (a mirror or a flip fails).
use super::*;
use cubarium_gpu::fine::{Level, pack_voxel};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;

const GLASS_ROW: usize = 1;

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A one-level model (sixteenth-voxel lattice at the origin) whose glass voxels face +x.
fn glass_model(voxels: &[[u32; 3]]) -> Model {
    let size = 0.0625;
    Model {
        name: "indep".into(),
        finest: size,
        rigged: true,
        levels: vec![Level {
            size,
            origin: [0.0; 3],
            dims: [16; 3],
            voxels: voxels.len(),
            faces: voxels.iter().map(|&c| [pack_voxel(c, 1), GLASS_ROW as u32]).collect(),
            skin: Vec::new(),
            quads: Vec::new(),
        }].into(),
        palette: vec![Colour { base: [0.8; 3], emit: None }, Colour { base: srgb_linear(GLASS), emit: None }],
        centre: [0.0; 3],
        radius: 1.0,
        top: 1.0,
    }
}

/// The face's top-left pixel lights the glass voxel at the top-left of the picture of a viewer
/// facing the drone, for drones turned several ways; and across all glass voxels the image's
/// columns run left to right on screen and its rows top to bottom.
#[test]
fn the_faces_top_left_pixel_is_top_left_to_a_viewer_facing_the_drone() {
    // A 3 (z) x 2 (y) pane at x 8: the face is exactly its size, so every pixel is one voxel.
    let mut voxels = Vec::new();
    for y in [2u32, 3] {
        for z in [4u32, 5, 6] {
            voxels.push([8, y, z]);
        }
    }
    let (w, h) = (3u32, 2u32);
    let mut m = glass_model(&voxels);
    let face = map_face(&mut m, &[GLASS_ROW], [w, h]).unwrap();

    // Only pixel (0, 0) lit, fully opaque red; the rest clear.
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
    let rows = face_rows(&face, &rgba).expect("an image of the face's size");

    let level = &m.levels[0];
    let pixel_of_face = |k: usize| -> (u32, u32) {
        let row = level.faces[k][1] & 0xfff;
        assert!(row >= face.first && row < face.first + w * h, "glass voxel {k} names a face row, got {row}");
        let i = row - face.first;
        (i % w, i / w)
    };

    let size = (800u32, 800u32);
    for yaw in [30.0f32, 90.0, 200.0, -75.0] {
        let pos = [50.0, 20.0, 40.0];
        let hd = yaw.to_radians();
        let fwd = [hd.sin(), 0.0, hd.cos()];
        let up = [0.0, 1.0, 0.0];
        let side = cross(fwd, up);
        let world = |c: [u32; 3]| -> [f32; 3] {
            let mid: [f32; 3] = std::array::from_fn(|a| level.origin[a] + (c[a] as f32 + 0.5) * level.size);
            std::array::from_fn(|k| pos[k] + fwd[k] * mid[0] + up[k] * mid[1] + side[k] * mid[2])
        };
        // The viewer 3 voxels in front of the drone, looking back at it (yaw + 180).
        let viewer = CoreCamera::perspective(world([8, 2, 5]), yaw + 180.0, 0.0, 35.0, 3.0);
        let view = viewer.view(size);
        let screen: Vec<[f32; 2]> = voxels
            .iter()
            .map(|&c| {
                let p = view.project(world(c), size).expect("the glass is in front of the viewer");
                [p[0], p[1]]
            })
            .collect();

        // The lit voxel is the one leftmost and highest on the viewer's screen.
        let lit: Vec<usize> = (0..voxels.len()).filter(|&k| rows[(level.faces[k][1] & 0xfff) as usize - face.first as usize].emit.is_some()).collect();
        assert_eq!(lit.len(), 1, "yaw {yaw}: exactly one glass voxel shows the one lit pixel, got {lit:?}");
        let l = lit[0];
        for k in 0..voxels.len() {
            if k != l {
                assert!(screen[l][0] <= screen[k][0] + 1e-3, "yaw {yaw}: the lit (top-left) pixel at screen x {} is right of glass voxel {k} at x {}", screen[l][0], screen[k][0]);
                assert!(screen[l][1] <= screen[k][1] + 1e-3, "yaw {yaw}: the lit (top-left) pixel at screen y {} is below glass voxel {k} at y {}", screen[l][1], screen[k][1]);
            }
        }
        // Every pair: a later column is further right on screen, a later row further down.
        for a in 0..voxels.len() {
            for b in 0..voxels.len() {
                let (pa, pb) = (pixel_of_face(a), pixel_of_face(b));
                if pa.0 < pb.0 {
                    assert!(screen[a][0] < screen[b][0], "yaw {yaw}: column {} drawn right of column {} (screen x {} vs {})", pa.0, pb.0, screen[a][0], screen[b][0]);
                }
                if pa.1 < pb.1 {
                    assert!(screen[a][1] < screen[b][1], "yaw {yaw}: row {} drawn below row {} (screen y {} vs {})", pa.1, pb.1, screen[a][1], screen[b][1]);
                }
            }
        }
    }
}

/// "At least half opaque" read in RGBA8 as alpha >= 128 (128/255 = 0.502; 127/255 = 0.498).
/// A lit pixel glows its own colour at full strength (alpha only decides lit or clear, the
/// colour is not dimmed by it); a clear pixel shows the glass whatever colour it carries.
#[test]
fn half_opaque_glows_its_own_colour_and_clearer_shows_the_glass() {
    let glass = Colour { base: srgb_linear(GLASS), emit: None };
    let face = Face { first: 40, size: [4, 1], glass, left: 0.0, top: 0.0, pixel: 1.0 };
    let rgba = [
        255, 255, 255, 127, // white, just under half: the glass, not white
        0x0a, 0xc8, 0x1e, 128, // green, just half: glows that green
        0x80, 0x20, 0xf0, 255, // violet, opaque: glows violet
        0xff, 0x00, 0x00, 0, // red, transparent: the glass
    ];
    let rows = face_rows(&face, &rgba).expect("four pixels for a 4 x 1 face");
    assert_eq!(rows.len(), 4, "a row a pixel");
    assert_eq!(rows[0], glass, "alpha 127 is under half opaque: the glass");
    let green = srgb_linear(0x0ac81e);
    assert_eq!(rows[1].emit, Some(green), "alpha 128 is half opaque: glows its own colour, undimmed");
    let violet = srgb_linear(0x8020f0);
    assert_eq!(rows[2].emit, Some(violet), "an opaque pixel glows its own colour");
    assert_eq!(rows[3], glass, "a transparent red pixel is the glass, not red");

    for bad in [0usize, 4 * 4 - 4, 4 * 4 + 4, 4 * 4 + 1, 4 * 3 * 4] {
        assert!(face_rows(&face, &vec![255u8; bad]).is_none(), "an image of {bad} bytes is not a 4 x 1 face: refused");
    }
}
