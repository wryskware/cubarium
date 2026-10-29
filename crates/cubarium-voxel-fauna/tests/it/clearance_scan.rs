//! Compare the empty-space shortcut with the original full clearance calculation.
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Body, StepLimits, disc_clear_on_face};
use cubarium_voxel_flora::Site;

#[test]
fn empty_space_clearance_equals_the_ground_and_body_scan() {
    for topology in [
        cubarium_voxel::Topology::Ring,
        cubarium_voxel::Topology::Torus,
    ] {
        let c = Config {
            width: 20,
            depth: 12,
            height: 260,
            voxel_m: 0.125,
            topology,
            ..Config::default()
        };
        let mut cells = vec![Material::Air; c.cells()];
        for z in 0..c.depth {
            for x in 0..c.width {
                let y = 124 + (x + 2 * z) % 7;
                cells[c.index(i64::from(x), y, z)] = Material::Rock;
                cells[c.index(i64::from(x), 254 + x % 3, z)] = Material::Rock;
                if x % 5 == 0 {
                    cells[c.index(i64::from(x), 134, z)] = Material::Rock;
                }
                if x == 10 {
                    cells[c.index(i64::from(x), 128, z)] = Material::Door;
                }
            }
        }
        let world = World::from_terrain(c, cells).unwrap();
        let (mut clear, mut blocked, mut lifted) = (0, 0, 0);
        for view in [world.view(), world.view().doors_open()] {
            for i in 0..180u32 {
                let x = (i * 7) % view.config.width;
                let z = (i * 11) % view.config.depth;
                let cx = (f64::from(x) + 0.5) * view.config.voxel_m;
                let cz = (f64::from(z) + 0.5) * view.config.voxel_m;
                let y = [122, 125, 127, 128, 130, 254, 256, 259][i as usize % 8];
                let r = [0.0, 0.0625, 0.23, 1.1][i as usize % 4];
                let room = [1, 3, 27][(i / 3) as usize % 3];
                let step = StepLimits {
                    up: [0, 2, 9, u32::MAX][(i / 5) as usize % 4],
                    down: [0, 4, 11][(i / 7) as usize % 3],
                };
                let body = Body {
                    length_m: 2.0 * r,
                    width_m: 2.0 * r,
                    height_m: f64::from(room) * view.config.voxel_m,
                    eye_m: 0.0,
                    mouth_floor_m: 0.0,
                    mouth_ceiling_m: 0.0,
                    contact_m: 0.0,
                    mouth_reach_m: 0.0,
                };
                let (want, ground) = scan(&view, cx, cz, y, r, room, step);
                let got = disc_clear_on_face(&view, &body, Site { x, y, z }, step);
                assert_eq!(
                    got, want,
                    "{topology:?} probe {i} y={y} r={r} room={room} step={step:?}"
                );
                clear += usize::from(got);
                blocked += usize::from(!got);
                lifted += usize::from(ground > y);
            }
        }
        assert!(
            clear > 0 && blocked > 0 && lifted > 0,
            "fixture exercises both answers and lifting"
        );
    }
}

// Original two-pass algorithm, expressed through the public column queries. It always
// checks the ground before body clearance; it has no empty-space shortcut.
fn scan(
    view: &cubarium_voxel::VoxelView<'_>,
    cx: f64,
    cz: f64,
    y: u32,
    r: f64,
    room: u32,
    step: StepLimits,
) -> (bool, u32) {
    let v = view.config.voxel_m;
    let mut columns = Vec::new();
    for x in ((cx - r) / v).floor() as i64..=((cx + r) / v).floor() as i64 {
        for z in ((cz - r) / v).floor() as i64..=((cz + r) / v).floor() as i64 {
            let Some(wz) = view.config.wrap().z(z) else {
                continue;
            };
            let dx = cx - cx.clamp(x as f64 * v, (x as f64 + 1.0) * v);
            let dz = cz - cz.clamp(z as f64 * v, (z as f64 + 1.0) * v);
            if dx * dx + dz * dz < r * r {
                columns.push((x, wz));
            }
        }
    }
    let ground = columns
        .iter()
        .filter_map(|&(x, z)| view.nearest_support(x, z, y, step.down, step.up))
        .fold(y, u32::max);
    let clear = !columns
        .iter()
        .any(|&(x, z)| view.solid_in(x, z, ground + 1, ground + room));
    (clear, ground)
}
