//! WARDIAN-FLOOD: a `.voxel` save's water stocks and room, and how high its void would fill if
//! every store's water stood in it (`save_stocks PATH.voxel`).

use cubarium_voxel::World;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("PATH.voxel");
    let w = World::load(&std::fs::read(&path)?)?;
    let v = w.view();
    let c = v.config;
    let plane = c.width as usize * c.depth as usize;
    let vol = c.voxel_volume();
    let mut void_rows = vec![0usize; c.height as usize];
    for (i, m) in v.material.iter().enumerate() {
        if !m.is_solid() {
            void_rows[i / plane] += 1;
        }
    }
    let void: usize = void_rows.iter().sum();
    let all = v.total_water_m3();
    // Fill the void from the bottom with all of the world's water: the row it reaches.
    let (mut left, mut reach) = (all / vol, 0usize);
    for (y, &n) in void_rows.iter().enumerate() {
        if left <= 0.0 {
            break;
        }
        left -= n as f64;
        reach = y;
    }
    println!(
        "tick {} size {}x{}x{} voxel_m {} closed_budget {} backend {:?} climate {:?}\n\
         total {:.1} m3 = pooled {:.1} + pore {:.1} + atmosphere {:.1} + cloud {:.1} + aquifer {:.1} + reservoir {:.1} (stored {:.1})\n\
         void {} cells = {:.1} m3; wet {} cells; all water as free fills {:.1}% of the void, to row {} of {}\n\
         outlet {:?} open {} outlet_m3_per_s {} residual {:.3e}\n\
         void per row (bottom up): {:?}",
        w.tick(), c.width, c.height, c.depth, c.voxel_m, c.closed_water_budget, c.water_backend, c.climate,
        all, w.pooled_m3(), w.pore_m3(), w.atmosphere_m3(), w.cloud_m3(), v.aquifer_m3, w.reservoir_m3(), v.stored_m3(),
        void, void as f64 * vol, w.wet_cells(), 100.0 * all / (void as f64 * vol), reach, c.height,
        w.outlet_cell(), w.outlet_open(), c.outlet_m3_per_s, v.total_residual(), void_rows
    );
    Ok(())
}
