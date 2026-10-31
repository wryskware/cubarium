//! **Small worlds for topology tests** (WRAP-CORE, `design/wrap-both-ways-plan-2026-10-23.md`
//! §5): a flat world and a bowl of bedrock at any size, on a torus or a ring, and the same world
//! rolled across the seams, for every layer's twin tests (water, fauna, flora, the renderer).
//!
//! - [`config`]: a still-water config — no rain, no evaporation, an open budget, a dry
//!   aquifer, no spring or outlet, sleeping water off — so only what a test does moves water.
//! - [`flat`] and [`bowl`]: bedrock terrain under air (no soil, so no pores and no
//!   infiltration), built directly rather than through edits: terrain version 0, an empty
//!   change record.
//! - [`pour`]: settled water into a column. [`rolled`]: the same world shifted by whole
//!   columns, the translation a torus must not notice.
//!
//! Pure test support: nothing here is read by a running world.

use crate::{Command, Config, Material, Topology, WaterSleep, World};

/// A still-water config `width × height × depth` at 0.25 m cells on `topology`.
pub fn config(width: u32, height: u32, depth: u32, topology: Topology) -> Config {
    Config {
        width,
        height,
        depth,
        topology,
        seed: 7,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        water_sleep: WaterSleep {
            enabled: false,
            ..WaterSleep::default()
        },
        ..Config::default()
    }
}

/// [`config`] on a torus.
pub fn torus(width: u32, height: u32, depth: u32) -> Config {
    config(width, height, depth, Topology::Torus)
}

/// [`config`] on a ring: a torus test's twin.
pub fn ring(width: u32, height: u32, depth: u32) -> Config {
    config(width, height, depth, Topology::Ring)
}

/// A world of `config`'s shape whose terrain is bedrock from row 0 up to and including row
/// `ground(x, z)` in every column, air above; its water as [`World::empty`] founds it (none, for
/// [`config`]'s). `ground` is clamped below the top row, so every column has air.
pub fn terrain(config: Config, ground: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(config);
    let c = w.config.clone();
    {
        let material = std::sync::Arc::make_mut(&mut w.material);
        for z in 0..c.depth {
            for x in 0..c.width {
                let top = ground(x, z).min(c.height.saturating_sub(2));
                for y in 0..=top {
                    material[c.index(i64::from(x), y, z)] = Material::Bedrock;
                }
            }
        }
    }
    w.soil = crate::soil::Soil::build(&w.config, &w.material);
    w.rebuild_active_sets();
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// A world of `config`'s shape whose cell `(x, y, z)` is `material(x, y, z)`, row 0 bedrock
/// and the top row air whatever it says; its water as [`World::empty`] founds it (RAISED-LAKES'
/// fixtures: rock, soil and bedrock bowls under any config's climate).
pub fn shaped(config: Config, material: impl Fn(u32, u32, u32) -> Material) -> World {
    let mut w = World::empty(config);
    let c = w.config.clone();
    {
        let cells = std::sync::Arc::make_mut(&mut w.material);
        for z in 0..c.depth {
            for x in 0..c.width {
                for y in 1..c.height.saturating_sub(1) {
                    cells[c.index(i64::from(x), y, z)] = material(x, y, z);
                }
            }
        }
    }
    w.soil = crate::soil::Soil::build(&w.config, &w.material);
    w.rebuild_active_sets();
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// A flat world: bedrock rows `0..=ground` everywhere.
pub fn flat(config: Config, ground: u32) -> World {
    terrain(config, |_, _| ground)
}

/// A bowl's shape: its lowest column, its radius in cells, and its floor and rim rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bowl {
    /// The lowest column `(x, z)`.
    pub centre: (u32, u32),
    /// Cells from the centre at which the ground reaches the rim (and stays there).
    pub radius: f64,
    /// The ground's row at the centre.
    pub floor: u32,
    /// The ground's row at the radius and beyond.
    pub rim: u32,
}

impl Bowl {
    /// The ground's row at column `(x, z)` of a world wrapping as `wrap`: `floor + (rim -
    /// floor)·(d / radius)²` up to the rim, `d` the shortest distance to the centre (across
    /// the seams where the world wraps), rounded down.
    pub fn ground(&self, wrap: crate::Wrap, x: u32, z: u32) -> u32 {
        let dx = wrap.dx(i64::from(self.centre.0), i64::from(x)) as f64;
        let dz = wrap.dz(i64::from(self.centre.1), i64::from(z)) as f64;
        let s = ((dx * dx + dz * dz).sqrt() / self.radius.max(1e-9)).min(1.0);
        self.floor + (f64::from(self.rim.saturating_sub(self.floor)) * s * s) as u32
    }
}

/// A bowl world ([`Bowl`]): on a torus with its centre on a seam, its basin straddles it.
pub fn bowl(config: Config, shape: Bowl) -> World {
    let wrap = config.wrap();
    terrain(config, |x, z| shape.ground(wrap, x, z))
}

/// Pour `cells` cells of water into column `(x, z)` from its lowest air row up, as settled
/// water (each cell filled before the next), booked as user water like any
/// [`Command::AddWater`]. Panics if the column cannot take it all.
pub fn pour(w: &mut World, x: i64, z: u32, cells: f64) {
    let c = w.config().clone();
    let cell = c.voxel_volume();
    let from = (0..c.height).find(|&y| !w.view().material_at(x, y, z).is_solid()).unwrap_or(c.height);
    let mut left = cells * cell;
    for y in from..c.height {
        if left <= 1e-15 * cell {
            break;
        }
        left -= w.apply(Command::AddWater { x, y, z, volume_m3: left });
    }
    assert!(left <= 1e-12 * cell, "fixture: column ({x}, {z}) refused {left} m³");
}

/// `world` rolled by `(dx, dz)` columns: the cell at `(x, y, z)` moves to `(x + dx, y, z + dz)`
/// (wrapped; `dz` must be 0 on a ring), materials, free water and the pipes' face flows with
/// it, the ledger founded on what it holds. A bedrock fixture's whole water state: soil,
/// aquifer, springs and outlets are not carried (a fixture of [`terrain`] has none).
pub fn rolled(world: &World, dx: i64, dz: i64) -> World {
    let c = world.config.clone();
    let wrap = c.wrap();
    assert!(dz == 0 || wrap.wrap_z, "a ring does not roll in z");
    let mut w = World::empty(c.clone());
    let plane = wrap.columns();
    let to_col = |col: usize| {
        let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as i64);
        let (nx, nz) = wrap.col(x + dx, z + dz).expect("a rolled column stays in the world");
        nz as usize * c.width as usize + nx as usize
    };
    {
        let material = std::sync::Arc::make_mut(&mut w.material);
        for i in 0..c.cells() {
            let j = (i / plane) * plane + to_col(i % plane);
            material[j] = world.material[i];
            w.free.set(j, world.free[i]);
        }
    }
    let (fx, fz) = (&world.pipe_flow.x, &world.pipe_flow.z);
    if fx.len() == plane && fz.len() == plane {
        w.pipe_flow.x = vec![0.0; plane];
        w.pipe_flow.z = vec![0.0; plane];
        for col in 0..plane {
            let to = to_col(col);
            w.pipe_flow.x[to] = fx[col];
            w.pipe_flow.z[to] = fz[col];
        }
        w.pipe_flow.speed = world.pipe_flow.speed;
    }
    w.soil = crate::soil::Soil::build(&w.config, &w.material);
    w.rebuild_active_sets();
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// The cell `(x, y, z)` of `world` as [`rolled`] moves it: the index it lands on.
pub fn rolled_index(config: &Config, i: usize, dx: i64, dz: i64) -> usize {
    let (x, y, z) = config.coords(i);
    let (nx, nz) = config
        .wrap()
        .col(i64::from(x) + dx, i64::from(z) + dz)
        .expect("a rolled column stays in the world");
    config.index(i64::from(nx), y, nz)
}
