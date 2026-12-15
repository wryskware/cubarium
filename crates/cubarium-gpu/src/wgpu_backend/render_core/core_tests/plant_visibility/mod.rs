//! Device audit of the plant visibility optimization. Both draws use the same
//! camera, immutable feed, device, shading, compositing and presentation clock.
use super::super::camera::{NEAR, Projection, RayMap, transform};
use super::*;
use crate::plants::{Breeze, PlantMotion};
use crate::wgpu_backend::life_feed::{
    BIT_SETTLED, CULL_LAPS, KeyLayout, LifeCull, LifeDraw, LifeFeed, LifeTiming, LifeWind,
    ShapeCell, ShapeLib, list_room, plant_pick_slot, read_words,
};

const CLOCK: f32 = 4.0;
const GROW: f32 = 2.0;
const FOCUS: Vec3 = [20.5, 8.5, 10.5];
// The two visibility shaders from main at the audit's fork. The raster excerpt
// uses the unchanged preamble (box motion, glyph and feed rules) and shade tail.
const OLD_CULL: &str = include_str!("reference_cull.wgsl");
const OLD_RASTER: &str = include_str!("reference_raster.wgsl");
const RASTER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/shaders/rcore_plant.wgsl"
));

#[derive(Clone, Copy, Debug)]
struct Cell {
    at: [u32; 3],
    material: u8,
    crown: bool,
    age: f32,
    dying: bool,
    weight: f32,
}

fn wood(at: [u32; 3]) -> Cell {
    Cell {
        at,
        material: 0,
        crown: false,
        age: GROW,
        dying: false,
        weight: 0.0,
    }
}

fn crown(at: [u32; 3]) -> Cell {
    Cell {
        crown: true,
        ..wood(at)
    }
}

#[derive(Debug)]
struct Plant {
    cells: Vec<Cell>,
    tip: f32,
}

fn stand(cell: Cell, tip: f32) -> Plant {
    Plant {
        cells: vec![cell],
        tip,
    }
}

mod far_cover;
mod plant_cap_indep;
// NEAREST-COPY-TESTS: the independent pass on drawing a grown plant fine on its nearest copy alone.
mod nearest_copy_indep;
// DIRS-TESTS: a swaying grown plant in the plant layer draws the same with the cull by direction.
mod fine_dirs_plants_indep;
// QUAD-MERGE: a grown plant from merged quads draws the same samples as its faces alone.
mod quad_merge_plants;
// QUAD-MERGE-TESTS: the independent pass: quads tile faces; turns, dither, change, arena moves.
mod quad_merge_indep;
// GLOW-HAZE-TESTS: a fine plant's glow strength in the bloom, dry and under water.
mod glow_haze_indep;
// GLOW-EDGE-TESTS: a grown fine plant's glowing face is its lit face plus its glow.
mod glow_edge_plant_indep;
// HIDDEN-CULL: the card's camera cull tests every fine entry by itself.
mod fine_entry_cull;
// COVER-CULL: ground cover is skipped by the card's cull at one sample too.
mod cover_cull;
// HIDDEN-CULL-TESTS: the independent pass: the same picture and picks with the entry cull on and off.
mod fine_entry_cull_indep;
// COVER-CULL-TESTS: the independent pass: cover skipped at one sample, every picture the same.
mod cover_cull_indep;

type Visibility = (wgpu::RenderPipeline, Option<LifeCull>);

struct Audit {
    rig: Rig,
    core: RenderCore,
    main: Visibility,
    failures: Vec<String>,
}

impl Audit {
    fn new() -> Option<Self> {
        let require_device = std::env::var_os("CUBARIUM_PLANT_VIS_EVIDENCE").is_some();
        let rig = rig_with_params(VoxelParams {
            s: 8,
            plants: Some(PlantMotion {
                supersample: 2,
                feed_life: true,
                ..Default::default()
            }),
            ..params()
        });
        let mut rig = if require_device {
            rig.expect("plant visibility audit needs a device")
        } else {
            rig?
        };
        let adapter = rig.gpu.adapter.get_info();
        eprintln!("plant visibility device: {}", adapter.name);
        if require_device {
            assert!(
                adapter.name.contains("RTX 5080"),
                "audit selected {}",
                adapter.name
            );
        }

        // Trunks are solid on every face. Every crown glyph has a broad central
        // hole with solid borders, including on the cap and the bottom's row.
        let p = rig.r.params();
        let scene = Scene::empty();
        rig.key += 1;
        assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&scene.cells, W, H, D, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.sky.copy_from_slice(&scene.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.glyphs.fill(0);
            for glyph in 0..8 {
                let tile = usize::from(PART_CROWN) * 8 + glyph;
                let stride = (p.s * (p.s + p.rise)) as usize;
                for row in
                    st.glyphs[tile * stride..(tile + 1) * stride].chunks_exact_mut(p.s as usize)
                {
                    row[2..6].fill(0xfc);
                }
            }
        }));
        rig.r.force_look_for_test(crate::weather::noon(&p));
        rig.target
            .draw(&rig.gpu, &mut rig.r, ())
            .expect("fixture upload");

        let mut core = rig.core();
        core.set_presentation_seconds(Some(f64::from(CLOCK)));
        let (preamble, raster) = RASTER
            .split_once("struct PlantV {")
            .expect("visibility preamble");
        let (_, tail) = raster
            .split_once("const PLANT_SAMPLES")
            .expect("visibility tail");
        let source = format!("{preamble}{OLD_RASTER}const PLANT_SAMPLES{tail}");
        let main = core
            .life
            .reference_visibility(&rig.gpu, &source, OLD_CULL)
            .expect("main visibility");
        Some(Self {
            rig,
            core,
            main,
            failures: Vec::new(),
        })
    }

    fn publish(&mut self, plants: &[Plant]) -> LifeDraw {
        let mut lib = ShapeLib::new(KeyLayout {
            materials: 2,
            bands: 1,
            wilt_levels: 1,
            warm: 0,
            lip_material: 0,
        });
        let mut stands = Vec::new();
        for (slot, plant) in plants.iter().enumerate() {
            let [x, y, z] = plant.cells[0].at;
            let cells: Vec<_> = plant
                .cells
                .iter()
                .map(|c| ShapeCell {
                    offset: [
                        c.at[0] as i32 - x as i32,
                        c.at[1] as i32 - y as i32,
                        c.at[2] as i32 - z as i32,
                    ],
                    tag: if c.crown { 0x10 } else { 0 },
                    material: c.material,
                    rank: 0,
                })
                .collect();
            let shape = lib
                .push(
                    &cells,
                    cells.iter().map(|c| c.offset[1]).max().unwrap(),
                    None,
                )
                .unwrap();
            let mut s = super::life_feed::instance(slot as u32, shape, (x, y, z));
            s.bits |= BIT_SETTLED;
            stands.push(s);
        }
        let gpu = &self.rig.gpu;
        let mut feed = LifeFeed::new(gpu, (W, H, D), false, &lib).unwrap();
        feed.set_timing(LifeTiming {
            fade_s: GROW,
            grow_s: GROW,
            jitter: 0.0,
            colour_fade_s: 0.0,
        });
        feed.upsert(&stands);
        let mut enc = gpu.encoder("expand plant visibility fixture");
        feed.record_expand(gpu, &mut enc, None).unwrap();
        gpu.queue.submit([enc.finish()]);
        let out = feed.read(gpu).unwrap();
        let mut colours = std::collections::BTreeMap::new();
        for (slot, plant) in plants.iter().enumerate() {
            let range = out.offsets[slot] as usize..out.offsets[slot + 1] as usize;
            assert_eq!(
                range.len(),
                plant.cells.len(),
                "fixture must retain overlaps"
            );
            for i in range {
                let c = cell_at(out.cells[i][0]);
                let spec = plant
                    .cells
                    .iter()
                    .find(|p| p.at == c)
                    .expect("expanded fixture cell");
                let rgb = if spec.material == 0 {
                    [0.68, 0.10, 0.05]
                } else {
                    [0.05, 0.64, 0.12]
                };
                if let Some(prior) = colours.insert(out.keys[i], rgb) {
                    assert_eq!(prior, rgb, "distinct fixture pigments need different keys");
                }
            }
        }
        let styles: Vec<_> = colours
            .into_iter()
            .map(|(key, rgb)| (key, VoxelStyle::new(rgb, rgb, rgb)))
            .collect();
        feed.colour_rows(&styles);
        let mut enc = gpu.encoder("publish plant visibility fixture");
        feed.record_expand(gpu, &mut enc, None).unwrap();
        let wind = LifeWind {
            breeze: Breeze {
                period_s: 0.0,
                ..Default::default()
            },
            seconds: 0.0,
            rain: [0.0; 3],
        };
        let draw = feed
            .record_draw(gpu, &mut enc, CLOCK, &wind, &[1.0; 20])
            .unwrap();
        gpu.queue.submit([enc.finish()]);

        // Set the draw's clock-relative ages and signed tips directly so equal
        // depth, near-plane contact, and the two sway extrema are reproducible.
        // Keep the feed's real directory, physical addresses and colour rows.
        let directory = read_words(gpu, &draw.out.offsets, draw.out.offsets.size()).unwrap();
        let mut bytes = read_words(gpu, &draw.out.cells, draw.out.cells.size()).unwrap();
        for (slot, plant) in plants.iter().enumerate() {
            let base = directory[slot] as usize;
            for word in bytes[base * 4..(base + plant.cells.len()) * 4].chunks_exact_mut(4) {
                let c = cell_at(word[0]);
                let spec = plant
                    .cells
                    .iter()
                    .find(|p| p.at == c)
                    .expect("published fixture cell");
                let weight = (spec.weight * 4095.0).round() as u32;
                word[1] = slot as u32 | (u32::from(spec.dying) << 19) | (weight << 20);
                word[2] = (CLOCK - spec.age).to_bits();
            }
        }
        gpu.queue
            .write_buffer(&draw.out.cells, 0, bytemuck::cast_slice(&bytes));
        let tips: Vec<_> = plants.iter().map(|p| p.tip).collect();
        draw.write_tips(gpu, &tips);
        self.core.set_life_draw(Some(draw.clone()));
        draw
    }

    fn frame(&mut self, view: &CoreView) -> Frame {
        self.frame_with_indices(view, false)
    }

    fn frame_with_indices(&mut self, view: &CoreView, indexed_plant_quads: bool) -> Frame {
        self.core.reset_history();
        let look = CoreLook {
            indexed_plant_quads,
            life: true,
            water: false,
            haze: false,
            ..plain()
        };
        let image = self.rig.shot(&mut self.core, view, look);
        let samples = self.core.life.plant_sample_ids();
        assert_eq!((samples.width(), samples.height()), (2 * PIC.0, 2 * PIC.1));
        Frame {
            image,
            samples: read_raw(&self.rig.gpu, samples, 8),
        }
    }

    fn pair(&mut self, label: &str, view: &CoreView) -> Frame {
        self.pair_with_main_cull(label, view, false)
    }

    fn pair_with_main_cull(&mut self, label: &str, view: &CoreView, cull: bool) -> Frame {
        assert!(
            self.core.culls_life(view),
            "{label}: fixture must enter the cull"
        );
        self.compare_visibility(label, view, cull)
    }

    fn compare_visibility(&mut self, label: &str, view: &CoreView, main_cull: bool) -> Frame {
        self.core.life.swap_visibility(&mut self.main);
        self.core.set_cull_life(main_cull);
        let want = self.frame(view);
        self.core.set_cull_life(true);
        self.core.life.swap_visibility(&mut self.main);
        let got = self.frame(view);
        self.compare(label, &want, &got);
        want
    }

    fn compare(&mut self, label: &str, want: &Frame, got: &Frame) {
        let rgba = changes(&want.image.rgba, &got.image.rgba, 4);
        let pick: Vec<_> = want
            .image
            .surface
            .iter()
            .zip(&got.image.surface)
            .enumerate()
            .filter_map(|(i, (a, b))| (a != b).then_some(i))
            .collect();
        assert_eq!(want.image.surface.len(), got.image.surface.len());
        let samples = changes(&want.samples, &got.samples, 8);
        if rgba.is_empty() && pick.is_empty() && samples.is_empty() {
            return;
        }
        let first = pick.first().map(|&i| {
            (
                (i as u32 % PIC.0, i as u32 / PIC.0),
                want.image.surface[i],
                got.image.surface[i],
            )
        });
        let first_sample = samples.first().map(|&i| {
            let words = |raw: &[u8]| -> [u32; 2] {
                std::array::from_fn(|j| {
                    u32::from_le_bytes(raw[8 * i + 4 * j..8 * i + 4 * (j + 1)].try_into().unwrap())
                })
            };
            (
                (i as u32 % (2 * PIC.0), i as u32 / (2 * PIC.0)),
                words(&want.samples),
                words(&got.samples),
            )
        });
        let failure = format!(
            "{label}: {} colour pixels, {} pick pixels, {} layer samples changed; first pick {first:?}; first sample {first_sample:?}",
            rgba.len(),
            pick.len(),
            samples.len()
        );
        eprintln!("{failure}");
        if let Some(root) = std::env::var_os("CUBARIUM_PLANT_VIS_EVIDENCE") {
            save_difference(
                std::path::Path::new(&root),
                label,
                want,
                got,
                &rgba,
                &pick,
                &samples,
            );
        }
        self.failures.push(failure);
    }

    fn finish(self) {
        self.rig.no_errors();
        assert!(self.failures.is_empty(), "{}", self.failures.join("\n"));
    }
}

struct Frame {
    image: Shot,
    samples: Vec<u8>,
}

impl Frame {
    fn picked(&self, slot: u32) -> bool {
        self.image
            .surface
            .iter()
            .any(|&s| plant_pick_slot(s) == Some(slot))
    }

    fn pick_at(&self, x: u32, y: u32) -> Option<u32> {
        plant_pick_slot(self.image.surface[(x + y * PIC.0) as usize])
    }
}

fn cell_at(bits: u32) -> [u32; 3] {
    [bits & 4095, (bits >> 12) & 1023, bits >> 22]
}

fn changes(a: &[u8], b: &[u8], stride: usize) -> Vec<usize> {
    assert_eq!(a.len(), b.len());
    a.chunks_exact(stride)
        .zip(b.chunks_exact(stride))
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect()
}

fn save_difference(
    root: &std::path::Path,
    label: &str,
    main: &Frame,
    branch: &Frame,
    rgba: &[usize],
    pick: &[usize],
    samples: &[usize],
) {
    std::fs::create_dir_all(root).unwrap();
    let ppm = |suffix: &str, rgb: Vec<u8>| {
        let mut bytes = format!("P6\n{} {}\n255\n", PIC.0, PIC.1).into_bytes();
        bytes.extend(rgb);
        std::fs::write(root.join(format!("{label}-{suffix}.ppm")), bytes).unwrap();
    };
    for (suffix, frame) in [("main", main), ("optimized", branch)] {
        ppm(
            suffix,
            frame
                .image
                .rgba
                .chunks_exact(4)
                .flat_map(|p| p[..3].iter().copied())
                .collect(),
        );
        std::fs::write(
            root.join(format!("{label}-{suffix}.pick")),
            bytemuck::cast_slice(&frame.image.surface),
        )
        .unwrap();
    }
    let mut diff = vec![0; 3 * (PIC.0 * PIC.1) as usize];
    for &i in rgba {
        diff[3 * i] = 255;
    }
    for &i in pick {
        diff[3 * i + 2] = 255;
    }
    for &i in samples {
        let x = i % (2 * PIC.0 as usize);
        let y = i / (2 * PIC.0 as usize);
        diff[3 * (y / 2 * PIC.0 as usize + x / 2) + 1] = 255;
    }
    ppm("difference", diff);
}

fn perspective(focus: Vec3, yaw: f32, pitch: f32, distance: f32) -> CoreView {
    // The public camera's fields allow diagnostics below horizontal or inside a
    // crown, beyond the interactive controller's orbit and zoom limits.
    CoreCamera {
        focus,
        yaw_deg: yaw,
        pitch_deg: pitch,
        zoom: distance,
        projection: Projection::Perspective { fov_y_deg: 55.0 },
        slice: None,
    }
    .view(PIC)
}

fn parallel(center: Vec3, from_x: bool, voxels_per_pixel: f32) -> CoreView {
    let (dir, across) = if from_x {
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0])
    } else {
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
    };
    let dx = mul(across, voxels_per_pixel);
    let dy = [0.0, -voxels_per_pixel, 0.0];
    let origin = sub(
        sub(sub(center, mul(dir, 20.0)), mul(dx, PIC.0 as f32 / 2.0)),
        mul(dy, PIC.1 as f32 / 2.0),
    );
    CoreView::parallel(
        RayMap {
            origin,
            origin_x: dx,
            origin_y: dy,
            dir,
            dir_x: [0.0; 3],
            dir_y: [0.0; 3],
            reach: 80.0,
        },
        None,
        PIC,
    )
}

#[test]
fn shared_faces_across_octants_and_clip_planes() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    audit.publish(&[stand(wood([20, 8, 10]), 0.0), stand(wood([21, 8, 10]), 0.0)]);
    for (i, yaw) in [40.0, 130.0, 220.0, 310.0].into_iter().enumerate() {
        for pitch in [-31.0, 31.0] {
            let name = format!("octant-{i}-{pitch}");
            let picture = audit.pair(&name, &perspective([21.0, 8.5, 10.5], yaw, pitch, 5.0));
            assert!(
                picture.picked(0) || picture.picked(1),
                "{name} must see the pair"
            );
        }
    }
    for yaw in [0.1, 179.9] {
        let name = format!("grazing-{yaw}");
        let picture = audit.pair(&name, &perspective([21.0, 8.5, 10.5], yaw, 0.0, 7.0));
        assert!(
            picture.picked(0) && picture.picked(1),
            "{name} must see both cells"
        );
    }
    let inside = perspective([21.0, 8.5, 10.5], 90.0, 0.0, 0.5);
    assert!((20.0..22.0).contains(&inside.eye[0]));
    assert!(audit.pair("inside-pair", &inside).picked(1));
    let near = perspective([20.0, 8.5, 10.5], 90.0, 0.0, NEAR);
    let p = transform(&near.view_proj, [20.0, 8.5, 10.5], 1.0);
    assert!(
        p[2].abs() < 0.00001,
        "front face touches the near plane: {p:?}"
    );
    let picture = audit.pair("near-plane", &near);
    assert!(
        picture.picked(0) || picture.picked(1),
        "a face is visible at the near plane"
    );
    audit.finish();
}

#[test]
fn a_cell_cannot_hide_a_face_it_does_not_cover() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    let front = wood([20, 8, 10]);
    let back = Cell {
        at: [20, 8, 11],
        material: 1,
        ..front
    };
    let center = [20.5, 8.5, 11.0];
    let head_on = perspective(center, 0.0, 0.0, 3.0);
    for (name, witness) in [
        (
            "growing-neighbour",
            Cell {
                age: GROW / 2.0,
                ..front
            },
        ),
        (
            "fading-neighbour",
            Cell {
                age: GROW / 2.0,
                dying: true,
                ..front
            },
        ),
        ("holed-neighbour", crown(front.at)),
    ] {
        audit.publish(&[stand(witness, 0.0), stand(back, 0.0)]);
        let main = audit.pair(name, &head_on);
        assert!(
            main.picked(0) && main.picked(1),
            "{name}: front and exposed rear must show"
        );
    }
    // The two boxes have the same rest x. Only the weighted front cell moves.
    let moving = Cell {
        weight: 1.0,
        ..front
    };
    audit.publish(&[Plant {
        cells: vec![moving, back],
        tip: 0.4,
    }]);
    let main = audit.pair("shear-on-one-plant", &head_on);
    assert!(
        main.image
            .surface
            .iter()
            .any(|&s| { plant_pick_slot(s) == Some(0) && (s[0] >> 21) == back.at[2] }),
        "the rear voxel of the same plant is exposed"
    );
    audit.publish(&[
        stand(moving, 0.4),
        stand(
            Cell {
                weight: 1.0,
                ..back
            },
            -0.1,
        ),
    ]);
    let main = audit.pair("two-phases", &head_on);
    assert!(
        main.picked(0) && main.picked(1),
        "the exposed edge of the rear cell shows"
    );

    // From -x, the cell at x=20 has swayed past the one at x=21. It is
    // first in feed order and adjacent at rest, but is now strictly farther.
    audit.publish(&[
        stand(
            Cell {
                weight: 1.0,
                ..front
            },
            1.5,
        ),
        stand(
            Cell {
                at: [21, 8, 10],
                ..back
            },
            0.0,
        ),
    ]);
    let main = audit.pair("rest-neighbour-now-behind", &parallel(FOCUS, true, 0.125));
    assert_eq!(main.pick_at(PIC.0 / 2, PIC.1 / 2), Some(1));
    audit.finish();
}

#[test]
fn coincident_and_holed_cells_keep_main_pick_order() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    let red = wood([20, 8, 10]);
    let green = Cell { material: 1, ..red };
    let view = parallel(FOCUS, false, 0.0625);

    // A strict less-depth test cannot replace the first writer of a tie.
    // Different paints check colour ownership; same paints allow deduplication
    // and still require the first stand ID.
    for (name, second) in [
        ("coincident-two-pigments", green),
        ("coincident-two-ids", red),
    ] {
        let draw = audit.publish(&[stand(red, 0.0), stand(second, 0.0)]);
        let main = audit.pair(name, &view);
        let i = ((PIC.1 / 2) * PIC.0 + PIC.0 / 2) as usize;
        let slot = plant_pick_slot(main.image.surface[i]).expect("front face at the centre");
        assert_eq!(draw.out.picks.stand(slot), Some(0xABC0));
        let rgb = &main.image.rgba[4 * i..4 * i + 3];
        assert!(
            rgb[0] > rgb[1],
            "the first stand's red pigment wins: {rgb:?}"
        );
    }

    let nearest = crown(red.at);
    let farther = Cell {
        at: [20, 8, 11],
        ..green
    };
    audit.publish(&[stand(farther, 0.0), stand(nearest, 0.0)]);
    let main = audit.pair("through-nearer-hole", &view);
    assert_eq!(main.pick_at(PIC.0 / 2, PIC.1 / 2), Some(0));
    assert!(main.picked(1), "the nearer cell wins at the solid border");

    // Give the holed cell the earlier id at exactly the same depth, first in
    // one pair and then across a chunk boundary. At a solid border the holed
    // cell wins; through the hole the solid one wins.
    for separated in [false, true] {
        let mut plants = vec![stand(nearest, 0.0)];
        if separated {
            let cells = (0..255)
                .map(|i| wood([i % 17 + 1, i / 17 + 1, 2]))
                .collect();
            plants.push(Plant { cells, tip: 0.0 });
        }
        let solid_slot = plants.len() as u32;
        plants.push(stand(green, 0.0));
        let draw = audit.publish(&plants);
        let name = if separated {
            "overlapping-chunks"
        } else {
            "overlapping-pair"
        };
        let main = audit.pair(name, &view);
        assert_eq!(main.pick_at(PIC.0 / 2, PIC.1 / 2), Some(solid_slot));
        assert!(main.picked(0), "{name}: the holed cell's border keeps ties");
        if separated {
            let n = read_words(&audit.rig.gpu, &draw.args, 16).unwrap()[1];
            assert_eq!(n, 257, "the solid cell starts the second chunk");
        }
    }
    audit.finish();
}

#[test]
fn half_open_edges_and_subpixel_cells_keep_sample_owners() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    audit.publish(&[stand(wood([20, 8, 10]), 0.0), stand(wood([20, 8, 11]), 0.0)]);
    // At quarter-voxel pixels, x=20 and x=21 land exactly on sample
    // centres when the projected centre is displaced by 1/4 output pixel.
    let view = parallel([20.5 - 0.0625, 8.5, 10.5], false, 0.25);
    for x in [20.0, 21.0] {
        let clip = transform(&view.view_proj, [x, 8.5, 10.0], 1.0);
        let layer_x = (clip[0] + 1.0) * PIC.0 as f32;
        assert!(
            (layer_x.fract() - 0.5).abs() < 0.0001,
            "a sample lies on the edge"
        );
    }
    assert!(audit.pair("half-open-exact-sample", &view).picked(0));

    let view = parallel([20.5 - 0.5, 8.5 + 0.5, 10.5], false, 2.0);
    let main = audit.pair("half-pixel-box", &view);
    // Two voxels per output pixel means one voxel per layer sample. The
    // front box is centred on (PIC.0 + 0.5, PIC.1 + 0.5) in the layer.
    // Every W voxels along x the ring presents the same box again.
    for (i, sample) in main.samples.chunks_exact(8).enumerate() {
        let (x, y) = (i as u32 % (2 * PIC.0), i as u32 / (2 * PIC.0));
        let expected = y == PIC.1 && x % W == PIC.0 % W;
        assert_eq!(sample != [0; 8], expected, "subpixel box at layer ({x}, {y})");
    }
    audit.finish();
}

#[test]
fn chunk_bounds_include_sway_and_wrap_before_cell_culling() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    // At rest this entire chunk (even the one-voxel cull margin) misses the
    // view. At peak sway its two cells straddle that screen edge.
    for (name, x, tip, center) in [
        ("positive-sway-at-left-edge", 10, 4.0, 20.25),
        ("negative-sway-at-right-edge", 30, -4.0, 20.75),
    ] {
        let cell = Cell {
            weight: 1.0,
            ..crown([x, 8, 10])
        };
        audit.publish(&[Plant {
            cells: vec![
                cell,
                Cell {
                    at: [x, 8, 11],
                    ..cell
                },
            ],
            tip,
        }]);
        let view = parallel([center, 8.5, 10.5], false, 0.125);
        assert!(
            audit.pair(name, &view).picked(0),
            "{name}: moved crown must show"
        );
    }
    audit.publish(&[stand(wood([20, 8, 10]), 0.0)]);
    let behind = perspective([20.5, 8.5, 17.0], 0.0, 0.0, 2.0);
    let main = audit.pair("chunk-behind-eye", &behind);
    assert!(!main.picked(0));
    assert!(main.samples.iter().all(|&b| b == 0));

    audit.publish(&[stand(wood([39, 8, 10]), 0.0), stand(wood([0, 8, 10]), 0.0)]);
    let ring = parallel([40.0, 8.5, 10.5], false, 0.125);
    let main = audit.pair("across-ring-laps", &ring);
    assert!(
        main.picked(0) && main.picked(1),
        "both copies bordering the seam show"
    );
    audit.finish();
}

#[test]
fn fine_replacement_and_real_list_overflow_keep_the_picture() {
    use super::super::{FineInstance, FinePlace, FineScene};
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};

    let Some(mut audit) = Audit::new() else {
        return;
    };
    let front = wood([20, 8, 10]);
    let rear = wood([20, 8, 11]);
    audit.publish(&[stand(front, 0.0), stand(rear, 0.0)]);
    let view = perspective([20.5, 8.5, 11.0], 0.0, 0.0, 3.0);
    let main = audit.pair("fine-off", &view);
    assert!(
        main.picked(0) && !main.picked(1),
        "the full front box blocks the rear"
    );

    let model = Model::build(
        &ModelSpec {
            name: "quarter-voxel replacement".into(),
            finest: 0.25,
            anchor: [0.0; 3],
            levels: 1,
            fill: Fill::Ball,
            rigged: false,
        },
        Grid::from_cells([([0, 0, 0], 0, 0)]),
        vec![Colour {
            base: [0.1, 0.3, 0.9],
            emit: None,
        }],
    )
    .unwrap();
    audit
        .core
        .set_fine(
            &audit.rig.gpu,
            &audit.rig.r,
            Some(FineScene {
                models: vec![model],
                instances: vec![FineInstance {
                    key: 0xABC0,
                    model: 0,
                    place: FinePlace::Plant {
                        root: FOCUS,
                        quarter: 0,
                        plant: Some(0),
                        exponent: 1.0,
                        top: 1.0,
                    },
                }],
                level: Some(0),
                ..Default::default()
            }),
        )
        .unwrap();
    let main = audit.pair_with_main_cull("fine-on", &view, true);
    assert!(
        !main.picked(0) && main.picked(1),
        "a fine model replaces the front voxel and exposes the rear"
    );
    assert!(audit.core.fine_stats().unwrap().instances > 0);

    // Parallel view down on multiple laps of a 32 by 20 bed. The list is
    // sized for one expansion; prove that the actual recording overflowed.
    let cells = (2..22)
        .flat_map(|z| (4..36).map(move |x| wood([x, 4, z])))
        .collect();
    let draw = audit.publish(&[stand(front, 0.0), Plant { cells, tip: 0.0 }]);
    let view = CoreCamera::orthographic([20.0, 4.5, 12.0], 0.0, 90.0, 320.0).view(PIC);
    let laps = super::super::life::life_laps(&view, (W, H, D), false, 8.0).len();
    assert!((2..=CULL_LAPS).contains(&laps));
    assert!(640 * laps as u64 > list_room((draw.out.cells.size() / 16) as u32));

    let main = audit.pair_with_main_cull("overflow-with-fine-replacement", &view, true);
    assert!(main.picked(1) && !main.picked(0));
    let headers = |c: &wgpu::Buffer| read_words(&audit.rig.gpu, c, 4 * laps as u64).unwrap();
    for heads in [
        headers(audit.main.1.as_ref().unwrap().list()),
        headers(audit.core.life.cull_list()),
    ] {
        assert!(
            heads.iter().all(|&p| p == u32::MAX),
            "overflow calls for the whole feed: {heads:?}"
        );
    }
    // The original overflow with fine off also has a brute-force reference:
    // rendering every cell maintains lap and slot order without any cull.
    audit
        .core
        .set_fine(&audit.rig.gpu, &audit.rig.r, None)
        .unwrap();
    let main = audit.pair_with_main_cull("overflow-fine-off", &view, true);
    audit.core.set_cull_life(false);
    let brute = audit.frame(&view);
    audit.compare("main-overflow-versus-all-cells", &brute, &main);
    audit.finish();
}

#[test]
fn generated_forests_match_main_at_near_middle_and_far_zoom() {
    let Some(mut audit) = Audit::new() else {
        return;
    };
    let mut state = 0xE08A_67C1u32;
    let mut next = |n| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    };
    for grove in 0..4 {
        let mut plants = Vec::new();
        for i in 0..(8 + next(9)) {
            let x = 15 + next(10);
            let z = 6 + next(10);
            let h = 1 + next(5);
            let tip = (next(17) as f32 - 8.0) * 0.25;
            let mut cells = Vec::new();
            for dy in 0..h {
                cells.push(Cell {
                    material: (i & 1) as u8,
                    ..wood([x, 3 + dy, z])
                });
            }
            for dx in [0, 1] {
                for dz in [0, 1] {
                    cells.push(Cell {
                        age: next(9) as f32 * 0.25,
                        dying: next(3) == 0,
                        weight: 1.0,
                        material: (i & 1) as u8,
                        ..crown([x + dx, 3 + h, z + dz])
                    });
                }
            }
            plants.push(Plant { cells, tip });
        }
        audit.publish(&plants);
        let yaw = next(360) as f32;
        let pitch = (25 + next(55)) as f32;
        for (zoom, dist) in [("near", 6.0), ("middle", 26.0), ("far", 110.0)] {
            let focus = [20.0, 5.0, 10.0];
            let label = format!("forest-{grove}-{zoom}");
            let mut view = perspective(focus, yaw, pitch, dist);
            let p = audit.rig.r.params();
            let margin = 8.0 + 2.0 * p.drape_cords.reach(p.s);
            if super::super::life::life_laps(&view, (W, H, D), false, margin).len() > CULL_LAPS {
                // A shallow view can span more laps than the GPU list holds.
                // Check its all-cells fallback, then exercise the list at the
                // same zoom with the frustum pitched down into the grove.
                assert!(!audit.core.culls_life(&view));
                let fallback = audit.compare_visibility(&format!("{label}-fallback"), &view, false);
                assert!(
                    fallback.image.surface.iter().any(|&s| plant_pick_slot(s).is_some()),
                    "{label} must show plants on the fallback"
                );
                view = perspective(focus, yaw, 65.0, dist);
            }
            let main = audit.pair(&label, &view);
            assert!(
                main.image
                    .surface
                    .iter()
                    .any(|&s| plant_pick_slot(s).is_some()),
                "forest {grove} {zoom} must show plants"
            );
        }
    }
    audit.finish();
}

#[test]
fn census_classifies_real_cell_edges_in_output_pixels() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([20, 8, 10]), 0.0)]);
    audit.core.set_counting(&audit.rig.gpu, true);
    // One full-grown voxel. Supersampling increases the sample count while
    // the output-pixel footprint stays the one given to the parallel camera.
    for (voxels_per_pixel, band) in [(1.25, 0), (1.0, 1), (0.4, 2), (0.2, 3)] {
        let view = parallel(FOCUS, false, voxels_per_pixel);
        let original = audit.frame(&view);
        let indexed = audit.frame_with_indices(&view, true);
        audit.compare("across a pixel in projected size", &original, &indexed);
        let counts = audit.core.work_counts(&audit.rig.gpu).unwrap();
        let instances: u32 = counts.plant_census_cells.chunks_exact(4).map(|s| s[band]).sum();
        assert!(instances > 0);
        assert_eq!(u64::from(instances), counts.life.plant_instances);
        let fragments: u32 = counts.plant_census_fragments.chunks_exact(4).map(|s| s[band]).sum();
        assert_eq!(fragments, counts.plant_frags);
    }
    audit.finish();
}

#[test]
fn indexed_quads_preserve_holes_seams_and_republished_picks() {
    let Some(mut audit) = Audit::new() else { return };
    let indexed_default = CoreLook::four_samples().indexed_plant_quads;
    assert!(indexed_default);
    audit.publish(&[stand(wood([20, 8, 10]), 0.0), stand(crown([21, 8, 10]), 0.0)]);
    let mid = parallel(FOCUS, false, 0.125);
    let reference = audit.frame_with_indices(&mid, false);
    let indexed = audit.frame_with_indices(&mid, indexed_default);
    assert!(indexed.picked(0) && indexed.picked(1), "both plants are visible within the ring");
    audit.compare("within the ring", &reference, &indexed);
    audit.core.set_counting(&audit.rig.gpu, true);
    let seam = parallel([W as f32, 8.5, 10.5], false, 0.125);
    let root = wood([W-1, 8, 10]);
    let rear = wood([0, 8, 11]);
    let front = crown([0, 8, 10]);
    for (label, front_cell) in [("open crown", front), ("browsed crown", Cell { dying: true, age: GROW, ..front })] {
        audit.publish(&[stand(root, 0.0), stand(front_cell, 0.0), stand(rear, 0.0)]);
        let reference = audit.frame(&seam);
        let before = audit.core.work_counts(&audit.rig.gpu).unwrap().plant_statistics;
        let indexed = audit.frame_with_indices(&seam, indexed_default);
        let after = audit.core.work_counts(&audit.rig.gpu).unwrap().plant_statistics;
        if let (Some(original), Some(reused)) = (before, after) {
            assert!(reused[0] < original[0], "the indexed draw must reuse vertex results");
            assert_eq!(original[1..3], reused[1..3], "both draws assemble and clip the same triangles");
        }
        assert!(indexed.picked(0) && indexed.picked(2), "both sides of the wrap and the rear stand through the hole");
        assert_eq!(indexed.picked(1), !front_cell.dying, "published grazing reaches the next draw");
        audit.compare(label, &reference, &indexed);
        let restored = audit.frame(&seam);
        audit.compare("switch off again", &reference, &restored);
    }
    audit.finish();
}

/// Four cells on one sight line, centred across four depth tiles. A single
/// uncovered pixel in any tile must keep them, including in a partial tile.
#[test]
fn a_plant_box_needs_an_occluder_in_every_touched_depth_tile() {
    let Some(mut audit) = Audit::new() else { return };
    let plants: Vec<_> = (10..14).map(|z| stand(wood([20, 8, z]), 0.0)).collect();
    let draw = audit.publish(&plants);
    let gpu = &audit.rig.gpu;
    let pipes = crate::wgpu_backend::life_feed::CullPipelines::build(gpu);
    let mut cull = LifeCull::for_visibility(gpu, &pipes);
    let size = (15, 15);
    let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
    let depth = gpu.texture("plant occlusion test", extent, wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rg32Float, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
    let source = depth.create_view(&Default::default());
    for (view, reach) in [(parallel(FOCUS, false, 0.125), 80.0), (perspective(FOCUS, 0.0, 0.0, 20.0), 0.0)] {
        let mut listed = |gap: Option<usize>, bias: f32| {
            // The first cell's front is at 19.5 voxels. Figures see past this
            // surface through the other depth channel.
            let mut pixels = [[18.0f32, 1e30]; 15 * 15];
            if let Some(i) = gap { pixels[i][0] = 1e30; }
            gpu.queue.write_texture(depth.as_image_copy(), bytemuck::cast_slice(&pixels),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8 * size.0), rows_per_image: None }, extent);
            cull.set_depth(gpu, &source, size, &draw, reach, bias);
            let mut enc = gpu.encoder("plant occlusion test");
            cull.record(gpu, &mut enc, &draw, view.view_proj, &[[0.0; 3]], 0.0, &[]).unwrap().unwrap();
            gpu.queue.submit([enc.finish()]);
            cull.listed(gpu, 1).unwrap()
        };
        assert_eq!(listed(None, 0.0), 0, "all behind terrain");
        for i in [0, 14, 14 * 15, 15 * 15 - 1] {
            assert_eq!(listed(Some(i), 0.0), 4, "gap at {i}");
        }
        assert_eq!(listed(None, 2.0), 1, "the plant bias keeps only the first cell");
        assert_eq!(listed(None, 0.0), 0, "no stale depth or bias");
    }
    audit.finish();
}

#[test]
fn overflow_preserves_visible_copies_on_both_sides_of_the_packed_address_limit() {
    let Some(mut audit) = Audit::new() else { return };
    let cells: Vec<_> = (4..6).flat_map(|y| (2..22).flat_map(move |z| (4..36).map(move |x| wood([x, y, z])))).collect();
    let count = cells.len();
    let draw = audit.publish(&[Plant { cells, tip: 0.0 }]);
    assert!(6 * count as u64 > list_room((draw.out.cells.size() / 16) as u32), "six copies overflow");
    let gpu = &audit.rig.gpu;
    let pipes = crate::wgpu_backend::life_feed::CullPipelines::build(gpu);
    let mut cull = LifeCull::for_visibility(gpu, &pipes);
    let view = CoreCamera::orthographic([20.0, 4.5, 12.0], 0.0, 90.0, 320.0).view(PIC);
    // A zero depth cannot prove occlusion. Only the last copy is off screen.
    let depth = gpu.texture("empty plant occluder", wgpu::Extent3d { width: PIC.0, height: PIC.1, depth_or_array_layers: 1 },
        wgpu::TextureDimension::D2, wgpu::TextureFormat::Rg32Float, wgpu::TextureUsages::TEXTURE_BINDING);
    cull.set_depth(gpu, &depth.create_view(&Default::default()), PIC, &draw, view.rays.reach, 0.0);
    let base = read_words(gpu, &draw.out.offsets, 4).unwrap()[0];
    for n in [7u32, 8] {
        let mut laps: Vec<_> = (0..n - 1).map(|i| [(i as f32 - 3.0) * W as f32, 0.0, 0.0]).collect();
        laps.push([10000.0, 0.0, 0.0]);
        let mut enc = gpu.encoder("plant visibility overflow");
        let listed = cull.record(gpu, &mut enc, &draw, view.view_proj, &laps, 0.0, &[]).unwrap().unwrap();
        gpu.queue.submit([enc.finish()]);
        let list = read_words(gpu, &listed.list, listed.list.size()).unwrap();
        assert!(list[..n as usize].iter().all(|&h| h == u32::MAX));
        assert_eq!(list.last(), Some(&(0x80000000 | n)));
        for (i, &word) in list[CULL_LAPS..CULL_LAPS + count].iter().enumerate() {
            assert_eq!(word & ((1 << n) - 1), (1 << (n - 1)) - 1);
            if n == 7 { assert_eq!((word & 0x7fffffff) >> 7, base + i as u32); }
        }
    }
    audit.finish();
}

#[test]
fn indexed_commands_fit_the_lap_limit_and_reuse_storage_after_grazing() {
    let Some(mut audit) = Audit::new() else { return };
    let pipes = crate::wgpu_backend::life_feed::CullPipelines::build(&audit.rig.gpu);
    let mut cull = LifeCull::for_visibility(&audit.rig.gpu, &pipes);
    cull.set_indexed(&audit.rig.gpu, true);
    let view = parallel(FOCUS, false, 0.125);
    let laps = [[0.0; 3]; CULL_LAPS];
    let mut first_buffers = None;
    for (age, expected) in [(0.0, 1), (GROW, 0)] {
        let cell = Cell { dying: true, age, ..wood([20, 8, 10]) };
        let draw = audit.publish(&[stand(cell, 0.0)]);
        let gpu = &audit.rig.gpu;
        let mut enc = gpu.encoder("maximum indexed plant commands");
        let listed = cull.record(gpu, &mut enc, &draw, view.view_proj, &laps, 0.0, &[]).unwrap().unwrap();
        gpu.queue.submit([enc.finish()]);
        let args = read_words(gpu, &listed.args, listed.args.size()).unwrap();
        for lap in 0..laps.len() {
            let direct = &args[4*lap..4*lap+4];
            let start = listed.indexed_args_offset(lap) as usize / 4;
            assert_eq!(direct[1], expected, "current plant count at lap {lap}");
            assert_eq!(&args[start..start+5], &[direct[0], expected, 0, direct[2], 0]);
        }
        assert_eq!(listed.indexed_args_offset(laps.len()-1) + 20, listed.args.size());
        let buffers = (listed.args, listed.quads.expect("one shared index buffer"));
        if let Some(before) = &first_buffers {
            assert_eq!(before, &buffers, "a flora change reuses both fixed-size buffers");
        } else { first_buffers = Some(buffers); }
    }
    audit.finish();
}

/// PLANT-WHY: with no probe named, a counted frame (which draws the visibility pass twice: as
/// the timed frames draw it, under a statistics query, then with the counting build, which
/// clears and redraws every sample) leaves the picture, the pick and the layer as the uncounted
/// frame has them, and reports the pass's draws, vertices, jobs and statistics in their own
/// relations: one draw a lap, three candidate faces (18 vertices) an instance, the instances by
/// lap summing to the instances, every listed job one of the shade's distinct texels.
#[test]
fn a_counted_frame_with_no_probe_keeps_the_picture_and_reports_its_draws() {
    use crate::wgpu_backend::render_core::plant_why::PlantWhy;
    let Some(mut audit) = Audit::new() else {
        return;
    };
    assert_eq!(PlantWhy::get(), PlantWhy::Off, "run with CUBARIUM_PLANT_WHY unset");
    audit.publish(&[
        stand(wood([20, 8, 10]), 0.0),
        stand(crown([21, 8, 10]), 0.3),
        stand(wood([22, 8, 12]), -0.2),
    ]);
    let view = perspective([21.0, 8.5, 10.5], 40.0, 31.0, 8.0);
    let plain = audit.frame(&view);
    audit.core.set_counting(&audit.rig.gpu, true);
    let counted = audit.frame(&view);
    let n = audit.core.work_counts(&audit.rig.gpu).expect("work counts");
    audit.core.set_counting(&audit.rig.gpu, false);
    audit.compare("counted against uncounted", &plain, &counted);
    let again = audit.frame(&view);
    audit.compare("uncounted after a counted frame", &plain, &again);

    let life = n.life;
    assert!(life.plant_laps > 0 && life.plant_instances > 0, "{n:?}");
    assert_eq!(life.plant_draws, life.plant_laps, "{n:?}");
    assert_eq!(life.plant_vertices, 18 * life.plant_instances, "{n:?}");
    let by_lap: u64 = n.plant_instances_by_lap.iter().copied().map(u64::from).sum();
    assert_eq!(by_lap, life.plant_instances, "{n:?}");
    assert!(n.plant_texels > 0 && n.plant_job_suns <= n.plant_suns, "{n:?}");
    if n.plant_jobs_listed > 0 {
        assert_eq!(n.plant_jobs_listed, n.plant_texels, "{n:?}");
    }
    let has_stats = audit.rig.gpu.device.features().contains(wgpu::Features::PIPELINE_STATISTICS_QUERY);
    assert_eq!(n.plant_stats.is_some(), has_stats, "{n:?}");
    if let Some(s) = n.plant_stats {
        assert!(s.vertices > 0 && s.fragments > 0, "{s:?}");
        assert!(0 < s.primitives_out && s.primitives_out <= s.primitives_in, "{s:?}");
    }
    eprintln!("counted plant frame: {n:?}");
    audit.finish();
}

#[test]
fn a_swaying_crown_reveals_clean_sky_between_its_extrema_on_a_stopped_camera() {
    let Some(mut audit) = Audit::new() else { return };
    let draw = audit.publish(&[stand(Cell { weight: 1., ..crown([20, 8, 10]) }, -1.5)]);
    audit.core.sync_meshes(&audit.rig.gpu, &audit.rig.r, &Scene::empty().cells).unwrap();
    let view = parallel(FOCUS, false, 0.12);
    let look = CoreLook { temporal: Some(super::temporal::SETTINGS), primary: super::super::Primary::Mesh { samples: 1 },
        life: true, water: false, haze: false, ..plain() };
    // A running world: plants sway on the frame clock.
    for i in 0..16 {
        audit.rig.run_clock(i);
        audit.rig.shot(&mut audit.core, &view, look);
    }
    let old = audit.rig.shot(&mut audit.core, &view, look);
    draw.write_tips(&audit.rig.gpu, &[1.5]);
    audit.rig.run_clock(17);
    let got = audit.rig.shot(&mut audit.core, &view, look);
    let sample = super::super::temporal::shift(view, PIC, audit.core.temporal.as_ref().unwrap().jitter);
    let now = audit.rig.shot(&mut audit.core, &sample, CoreLook { temporal: None, ..look });
    let exposed: Vec<_> = (0..old.surface.len()).filter(|&p| face(now.surface[p]) == 7
        && diff(&old.rgba, p, &now.rgba, p) > 24).collect();
    assert!(exposed.len() > 8 && now.surface.iter().any(|s| kind(*s) == 2));
    let worst = exposed.iter().map(|&p| diff(&got.rgba, p, &now.rgba, p)).max().unwrap();
    assert!(worst <= 1, "sway left {worst} colour levels on newly exposed sky");
    audit.rig.no_errors();
}

/// FINE-PLANTS-5: with no fine pass the plant pass binds its stand-in fine buffers, and they
/// must hold one whole entry of the shader's type, however large a grown entry grows.
#[test]
fn a_plant_frame_with_no_fine_instances_draws_cleanly() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([20, 8, 10]), 0.0)]);
    let picture = audit.frame(&perspective([20.5, 8.5, 10.5], 40.0, -31.0, 5.0));
    audit.rig.no_errors();
    assert!(picture.picked(0), "the coarse plant draws");
}
