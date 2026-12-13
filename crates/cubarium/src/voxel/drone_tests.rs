//! DRONE-THIRD: the face image onto the drone's glass, worked by hand.
use super::*;
use cubarium_gpu::fine::{Level, pack_voxel};

const GLASS_ROW: u32 = 1;

/// A level of edge `size` (model units) at the frame's origin with these voxels' +x faces,
/// each `(voxel, colour)`; bone 3 and crease 0x55 ride along in every face word.
fn level(size: f32, voxels: &[([u32; 3], u32)]) -> Level {
    Level {
        size,
        origin: [0.0; 3],
        dims: [16; 3],
        voxels: voxels.len(),
        faces: voxels.iter().map(|&(c, colour)| [pack_voxel(c, 1), colour | 3 << 12 | 0x55 << 18]).collect(),
        skin: Vec::new(),
        quads: Vec::new(),
    }
}

fn model(levels: Vec<Level>) -> Model {
    Model {
        name: "hand".into(),
        finest: 0.0625,
        rigged: true,
        levels: levels.into(),
        palette: vec![Colour { base: [0.9; 3], emit: None }, Colour { base: srgb_linear(GLASS), emit: None }],
        centre: [0.0; 3],
        radius: 1.0,
        top: 1.0,
    }
}

/// Glass voxels (x 5) at z 3..=7 and y 2..=4 at the finest level (sixteenths of a world voxel)
/// on a 7 x 5 face: one pixel's margin each side. The grid's left edge is z = 2/16, its top
/// y = 6/16 (glass up to 5/16, a pixel over it).
#[test]
fn a_glass_voxel_names_the_pixel_it_lies_on() {
    let mut m = model(vec![
        level(0.0625, &[([5, 2, 3], GLASS_ROW), ([5, 4, 7], GLASS_ROW), ([5, 3, 5], 0)]),
        // A coarse voxel (an eighth) over finest z 4..=5 and y 2..=3: the upper-left of those.
        level(0.125, &[([2, 1, 2], GLASS_ROW)]),
    ]);
    let face = map_face(&mut m, &[GLASS_ROW as usize], [7, 5]).unwrap();
    assert_eq!(face.first, 2, "the face's rows follow the model's own two colours");
    assert_eq!((face.left, face.top, face.pixel), (0.125, 0.375, 0.0625));
    assert_eq!(m.palette.len(), 2 + 35, "a row a pixel");
    assert!(m.palette[2..].iter().all(|c| *c == m.palette[1]), "clear to start: the glass");
    let colour = |l: usize, k: usize| m.levels[l].faces[k][1] & 0xfff;
    // The lowest, leftmost glass voxel: column 1 (past the margin), row 3 (the glass's bottom
    // row of three, under the top margin): 2 + 3 * 7 + 1.
    assert_eq!(colour(0, 0), 24);
    // The highest, rightmost: column 5, row 1.
    assert_eq!(colour(0, 1), 2 + 7 + 5);
    assert_eq!(colour(0, 2), 0, "the hull keeps its colour");
    // The coarse voxel's middle (z 5/16, y 3/16) lies on a pixel corner: pixel (2, 2).
    assert_eq!(colour(1, 0), 2 + 2 * 7 + 2);
    for l in &m.levels {
        for f in &l.faces {
            assert_eq!(f[1] >> 12, 3 | 0x55 << 6, "bone and crease kept");
        }
    }

    // A face lighting pixel (1, 3) blue, half-opaque pixel (0, 0) red, the rest clear.
    let mut rgba = vec![0u8; 35 * 4];
    rgba[(3 * 7 + 1) * 4..][..4].copy_from_slice(&[0x2a, 0x6c, 0xff, 255]);
    rgba[..4].copy_from_slice(&[255, 0, 0, 127]);
    let rows = face_rows(&face, &rgba).unwrap();
    let blue = srgb_linear(0x2a6cff);
    assert_eq!(rows[(colour(0, 0) - face.first) as usize], Colour { base: blue, emit: Some(blue) }, "the lit pixel glows on its voxel");
    assert_eq!(rows[(colour(0, 1) - face.first) as usize], face.glass, "a clear pixel is the glass");
    assert_eq!(rows[0], face.glass, "under half opaque is clear");
    assert!(face_rows(&face, &rgba[4..]).is_none(), "a picture of another size is refused");
}

#[test]
fn glass_wider_than_the_face_is_refused() {
    let mut m = model(vec![level(0.0625, &[([0, 0, 0], GLASS_ROW), ([0, 0, 9], GLASS_ROW)])]);
    assert!(map_face(&mut m, &[GLASS_ROW as usize], [9, 4]).is_err());
}

/// The installed drone loads: its glass fits the face, its emitters glow, and every glass
/// voxel at every level names a face row.
#[test]
fn the_installed_drone_loads_with_its_face() {
    let dir = crate::manifest_dir().join("../..").join(DIR);
    let d = load(&dir, 0.125).unwrap();
    assert_eq!(d.face.size, [FACE_W, FACE_H]);
    assert_eq!(d.face.first as usize + (FACE_W * FACE_H) as usize, d.model.palette.len());
    assert!(d.model.palette[..d.face.first as usize].iter().any(|c| c.emit.is_some()), "the cyan and magenta lights glow");
    assert!(d.rig.clip(HOVER_CLIP).is_some());
    for (k, l) in d.model.levels.iter().enumerate() {
        let on = l.faces.iter().filter(|f| f[1] & 0xfff >= d.face.first).count();
        assert!(on > 0, "level {k} draws glass from the face");
    }
}
