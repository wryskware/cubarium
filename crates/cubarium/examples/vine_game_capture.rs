//! Headless stage-one wall from vine_game_sheet.py. Arguments: scratch [look.toml].
//! The normal app and its draw lists never reference this specimen.
use anyhow::{Context, Result, ensure};
use cubarium::present::srgb_linear;
use cubarium::sink::{
    GpuTargetKind,
    gpu::{GpuShutdownGuard, VoxelGpuSink, VoxelGpuSinkOptions},
};
use cubarium::voxel::{
    Lighting, VoxelConfig,
    project::Projection,
    vine_fine::{self, Cell, Input, Look, Wall},
};
use cubarium_gpu::{
    fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec},
    wgpu_backend::render_core::{
        CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath,
    },
};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Face, FaceDraw, Flora, FloraConfig, SpurPhase};
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Deserialize)]
struct Row {
    face: Face,
    owner: u64,
    parent: Option<Face>,
    distance: u32,
    lip_root: bool,
    leafiness: f64,
    spur: SpurPhase,
}
#[derive(Deserialize)]
struct Fixture {
    rock: BTreeSet<Cell>,
    faces: Vec<Row>,
}
const STATES: [(&str, Option<f64>); 6] = [
    ("grown", None),
    ("bare", Some(0.0)),
    ("0.25", Some(0.25)),
    ("0.5", Some(0.5)),
    ("0.75", Some(0.75)),
    ("1.0", Some(1.0)),
];
const HEIGHT: f32 = 13.0;
const PANEL: (u32, u32) = (960, 720);

fn inputs(fixture: &Fixture, leaf: Option<f64>) -> Vec<Input> {
    fixture
        .faces
        .iter()
        .map(|r| {
            let dormant = leaf == Some(0.0);
            let draw = FaceDraw {
                face: r.face,
                owner: r.owner,
                rooted: r.distance == 0,
                leafiness: leaf.unwrap_or(r.leafiness),
                dormant,
                spur: if dormant && r.spur != SpurPhase::Fruit {
                    SpurPhase::Bare
                } else {
                    r.spur
                },
            };
            Input {
                draw,
                parent: r.parent,
                distance: r.distance,
                lip_root: r.lip_root,
            }
        })
        .collect()
}

fn model(level: &vine_fine::VineLevel, scale: i32, name: &str, look: &Look) -> Result<Model> {
    let grid = &level.grid;
    let cells = level
        .drawn
        .iter()
        .enumerate()
        .filter(|(_, w)| **w)
        .map(|(s, _)| (grid.voxel(s), grid.colour[s], 0));
    let palette = look
        .palette()
        .iter()
        .map(|&rgb| Colour {
            base: srgb_linear(rgb),
            emit: None,
        })
        .collect();
    let spec = ModelSpec {
        name: name.into(),
        finest: 1.0 / scale as f32,
        anchor: [0.0; 3],
        levels: 1,
        fill: Fill::Ball,
        rigged: false,
    };
    Model::build(&spec, Grid::from_cells(cells), palette).map_err(anyhow::Error::msg)
}

struct Shot<'a> {
    sink: &'a VoxelGpuSink,
    core: &'a mut RenderCore,
    folder: &'a Path,
}
impl Shot<'_> {
    fn take(
        &mut self,
        name: &str,
        model: Option<usize>,
        xshift: i32,
        size: (u32, u32),
    ) -> Result<()> {
        let focus = [22.0 + xshift as f32, 4.65, 30.7];
        let cam = CoreCamera::orthographic(focus, -26.565, 20.0, HEIGHT);
        let instances = model
            .into_iter()
            .map(|m| FineInstance {
                key: 1,
                model: m,
                place: FinePlace::Free {
                    pos: [0.0, -2.0, 0.0],
                    heading: std::f32::consts::FRAC_PI_2,
                },
            })
            .collect();
        self.core
            .set_fine_instances(instances, LodLook::default(), Some(0));
        self.core.forget_fine_levels();
        self.core.set_sky(SkyLook::for_camera(&cam));
        let look = CoreLook {
            life: model.is_some(),
            stamped: true,
            haze: false,
            water: false,
            sun: SunPath::March,
            ..CoreLook::four_samples()
        };
        let (gpu, renderer) = self.sink.renderer_parts();
        let (rgba, _) = self
            .core
            .render(gpu, renderer, &cam.view(size), look, size)?;
        cubarium_gpu::target::write_png(
            &self.folder.join(format!("{name}.png")),
            size.0,
            size.1,
            &rgba,
        )?;
        Ok(())
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let out = Path::new(args.first().context("scratch directory")?);
    let look = if let Some(file) = args.get(1) {
        toml::from_str(&fs::read_to_string(file)?)?
    } else {
        Look::default()
    };
    let fixture: Fixture = serde_json::from_slice(&fs::read(out.join("fixture.json"))?)?;
    let cfg = Config {
        width: 256,
        height: 24,
        depth: 64,
        voxel_m: 0.125,
        ..Config::default()
    };
    let solid = |p: Cell| {
        fixture.rock.contains(&p) || !(16..28).contains(&p[0]) || !(28..33).contains(&p[2])
    };
    let mut models = Vec::new();
    let mut draws = Vec::new();
    for (i, (name, leaf)) in STATES.into_iter().enumerate() {
        let input = inputs(&fixture, leaf);
        let shift = (i + 1) as u32 * 32;
        draws.extend(input.iter().map(|r| {
            let mut d = r.draw;
            d.face.x += shift;
            d.face.y -= 2;
            d
        }));
        let wall = Wall::new(&cfg, input);
        let cells = wall.cubes(&look, solid);
        if i == 0 {
            let list: Vec<_> = cells.iter().map(|(p, (_, t))| (p, *t as u16)).collect();
            fs::write(
                out.join("cubes.json"),
                serde_json::to_vec(&serde_json::json!({"palette":look.palette(),"cells":list}))?,
            )?;
        }
        let grids = vine_fine::levels(cells.iter().map(|(p, (_, t))| (*p, *t)));
        for (j, g) in grids.iter().enumerate() {
            let scale = 8 >> j;
            let m = model(g, scale, name, &look)?;
            let l = &m.levels[0];
            let mut projected = 0;
            for row in &fixture.faces {
                let f = row.face;
                let (dx, dy, dz) = f.dir.offset();
                let front = [
                    f.x as i32 + dx as i32,
                    f.y as i32 + dy as i32,
                    f.z as i32 + dz as i32,
                ];
                let n = [dx, dy, dz].iter().position(|&v| v != 0).unwrap();
                for u in 0..scale {
                    for v in 0..scale {
                        if (0..scale).any(|depth| {
                            let mut p = front.map(|q| q * scale);
                            p[n] += depth;
                            p[(n + 1) % 3] += u;
                            p[(n + 2) % 3] += v;
                            g.grid.index(p).is_some_and(|s| g.drawn[s])
                        }) {
                            projected += 1;
                        }
                    }
                }
            }
            println!(
                "{name} {scale} cubes {} faces {} cover {:.3}",
                l.voxels,
                l.faces.len(),
                projected as f64 / (fixture.faces.len() as f64 * f64::from(scale * scale))
            );
            models.push(m);
        }
        let plain = Grid::from_cells(
            wall.plain(|_| None)
                .iter()
                .map(|c| ([c.x as i32, c.y as i32, c.z as i32], 0, 0)),
        );
        println!(
            "{name} 1 cubes {} faces {} cover 1",
            plain.count(1.0),
            plain.faces(1.0, false).map_err(anyhow::Error::msg)?.len()
        );
    }
    if std::env::var_os("CUBARIUM_VINE_BAKE_ONLY").is_some() {
        return Ok(());
    }
    let _shutdown = GpuShutdownGuard;
    let mut world = World::empty(cfg.clone());
    let edits: Vec<_> = (0..=STATES.len())
        .flat_map(|i| {
            fixture.rock.iter().map(move |&[x, y, z]| CellEdit {
                x: i64::from(x) + 32 * i as i64,
                y: (y - 2) as u32,
                z: z as u32,
                material: Material::Rock,
            })
        })
        .collect();
    world.apply_batch(&edits);
    let mut vc = VoxelConfig {
        lighting: Lighting::Lit,
        haze: 0.0,
        vine_tiles: false,
        textures: false,
        ..VoxelConfig::default()
    };
    vc.sim.world = cfg.clone();
    vc.render.fine.enabled = false;
    let projection = Projection::new(vc.tilt_degrees, 4, 0, &cfg)?;
    let mut sink = VoxelGpuSink::new(
        &vc,
        projection,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&vc),
            ..Default::default()
        },
    )?;
    sink.set_cover_draws(Some(draws));
    let flora = Flora::new(FloraConfig::default());
    let fauna = Fauna::new(FaunaConfig::default());
    ensure!(
        sink.stage_view(&world.view(), flora.view(), fauna.view()),
        "first stage"
    );
    sink.render()?;
    ensure!(
        sink.wait_sky(std::time::Duration::from_secs(8)),
        "sky plane"
    );
    ensure!(
        sink.stage_view(&world.view(), flora.view(), fauna.view()),
        "lit stage"
    );
    sink.render()?;
    let (gpu, renderer) = sink.renderer_parts();
    ensure!(
        gpu.name.contains("5080"),
        "expected RTX 5080, got {}",
        gpu.name
    );
    println!("adapter {}", gpu.name);
    let mut core = RenderCore::new(gpu, renderer)?;
    core.sync_meshes(gpu, renderer, sink.cells())?;
    core.set_fine(
        gpu,
        renderer,
        Some(FineScene {
            models,
            ..FineScene::default()
        }),
    )?;
    core.set_fine_shadows(true);
    let mut shot = Shot {
        sink: &sink,
        core: &mut core,
        folder: out,
    };
    for (i, (name, _)) in STATES.iter().enumerate() {
        let shift = (i as i32 + 1) * 32;
        shot.take(&format!("plain-{name}-1"), None, shift, PANEL)?;
        for (j, scale) in [8, 4, 2].into_iter().enumerate() {
            shot.take(&format!("fine-{name}-{scale}"), Some(i * 3 + j), 0, PANEL)?;
        }
        if i < 2 {
            for (j, scale) in [8, 4, 2, 1].into_iter().enumerate() {
                let size = (
                    (HEIGHT * 2.0 * scale as f32 * 4.0 / 3.0).round() as u32,
                    (HEIGHT * 2.0 * scale as f32).round() as u32,
                );
                shot.take(&format!("native-plain-{name}-{scale}"), None, shift, size)?;
                if scale > 1 {
                    shot.take(
                        &format!("native-fine-{name}-{scale}"),
                        Some(i * 3 + j),
                        0,
                        size,
                    )?;
                }
            }
        }
    }
    Ok(())
}
