//! Count the complete saved wall once, in independently reproducible x ranges.
//! Output CSV: world cell, then (cubes, open quads) at eighth, quarter, half,
//! world scale. One model per occupied world cell, so interfaces between two
//! patches count twice. The unmodified plain pass handles the last level.
use anyhow::{Context, Result, ensure};
use cubarium::voxel::vine_fine::VineLevel;
use cubarium::voxel::vine_fine::{Cell, HALO, Input, Look, Tone, Wall, levels};
use cubarium_voxel::World;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufWriter, Write},
    path::Path,
};

const BRICK: i32 = 32;
fn counts(level: &VineLevel) -> (usize, usize) {
    let g = &level.grid;
    let (mut cubes, mut joins) = (0, 0);
    for (s, &drawn) in level.drawn.iter().enumerate() {
        if !drawn {
            continue;
        }
        cubes += 1;
        let p = g.voxel(s);
        for axis in 0..3 {
            let mut q = p;
            q[axis] += 1;
            joins += usize::from(g.index(q).is_some_and(|n| level.drawn[n]));
        }
    }
    (cubes, 6 * cubes - 2 * joins)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 4,
        "SAVE_DIR OUT.csv X_START X_END (world voxels)"
    );
    let dir = Path::new(&args[0]);
    let meta: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("meta.json"))?)?;
    let tick = meta["tick"].as_u64().context("save tick")?;
    let world = World::load(&fs::read(dir.join(format!("world-{tick}.voxel")))?)?;
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(
        &fs::read(dir.join(format!("flora-{tick}.bin")))?,
        &world,
    )?;
    let cfg = world.config();
    let (start, end): (i32, i32) = (args[2].parse()?, args[3].parse()?);
    ensure!(
        cfg.width.is_multiple_of(BRICK as u32) && cfg.depth.is_multiple_of(BRICK as u32),
        "requires whole horizontal bricks"
    );
    let cover = flora.view().cover;
    let draws = cover.restored_runner_draws(cfg, flora.config());
    let mut by_brick: BTreeMap<Cell, Vec<Input>> = BTreeMap::new();
    let mut front = BTreeSet::new();
    let mut cells_per_brick: BTreeMap<Cell, Vec<Cell>> = BTreeMap::new();
    let wrap = |mut p: Cell| {
        p[0] = p[0].rem_euclid(cfg.width as i32);
        if cfg.topology.wraps_z() {
            p[2] = p[2].rem_euclid(cfg.depth as i32);
        }
        p
    };
    for (draw, parent, distance) in draws {
        let f = draw.face;
        let p = [f.x as i32, f.y as i32, f.z as i32];
        let (dx, dy, dz) = f.dir.offset();
        let air = wrap([p[0] + dx as i32, p[1] + dy as i32, p[2] + dz as i32]);
        if front.insert(air) {
            cells_per_brick
                .entry(air.map(|v| v.div_euclid(BRICK)))
                .or_default()
                .push(air);
        }
        let vine = cover.vine(draw.owner).context("cover owner")?;
        let input = Input {
            draw,
            parent,
            distance,
            lip_root: f.y <= vine.root.y,
        };
        let low = p.map(|x| (x - HALO).div_euclid(BRICK));
        let high = p.map(|x| (x + HALO).div_euclid(BRICK));
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let origin = wrap([x * BRICK, y * BRICK, z * BRICK]);
                    if (start..end).contains(&origin[0])
                        && (0..cfg.height as i32).contains(&origin[1])
                        && (0..cfg.depth as i32).contains(&origin[2])
                    {
                        by_brick
                            .entry(origin.map(|v| v / BRICK))
                            .or_default()
                            .push(input);
                    }
                }
            }
        }
    }
    let mut out = BufWriter::new(fs::File::create(&args[1])?);
    let view = world.view();
    let look = Look::default();
    for (brick, input) in by_brick {
        let wall = Wall::new(cfg, input);
        let cubes = wall.cubes(&look, |[x, y, z]| {
            view.material_at(i64::from(x), y as u32, z as u32)
                .is_solid()
        });
        let mut patches: BTreeMap<Cell, Vec<(Cell, Tone)>> = BTreeMap::new();
        for (p, (_, t)) in cubes {
            let air = p.map(|v| v.div_euclid(8));
            if air.map(|v| v.div_euclid(BRICK)) == brick {
                patches.entry(air).or_default().push((p, t));
            }
        }
        for p in cells_per_brick.get(&brick).into_iter().flatten() {
            patches.entry(*p).or_default();
        }
        for ([x, y, z], cubes) in patches {
            write!(out, "{x},{y},{z}")?;
            for g in levels(cubes) {
                let (n, f) = counts(&g);
                write!(out, ",{n},{f}")?;
            }
            let plain = usize::from(front.contains(&[x, y, z]));
            writeln!(out, ",{plain},{}", 6 * plain)?;
        }
    }
    out.flush()?;
    Ok(())
}
