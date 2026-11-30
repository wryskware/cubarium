//! The world's state after a fixed run, as digests: for comparing two builds' simulations
//! bit for bit (RB-JOURNAL: the water change journal must not change any simulated value).
//!
//! `journal_state CONFIG [seed=1] [threads=8] [ticks=300] [torus=0]`
//!
//! Generates the config's `[world]`, opens a shower (a closed budget), then steps `ticks`
//! ticks on `threads`, with a dig, a plant's withdrawal and a pour every 25 ticks at places
//! drawn from the seed. Prints the water digest and the SHA-256 of the saved state every 100
//! ticks and at the end. Uses only API that predates the journal, so the same file builds on
//! main. Development measurement only.

use cubarium_voxel::{Command, Material, World};
use sha2::{Digest, Sha256};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().expect("journal_state CONFIG [seed=] [threads=] [ticks=]");
    let arg = |name: &str, default: u64| -> u64 {
        args.iter()
            .find_map(|a| a.strip_prefix(&format!("{name}=")).and_then(|v| v.parse().ok()))
            .unwrap_or(default)
    };
    let (seed, threads, ticks) = (arg("seed", 1), arg("threads", 8) as usize, arg("ticks", 300));
    let base = cubarium_voxel::world_config_from_file(std::path::Path::new(path)).expect("the config's [world]");
    let topology = if arg("torus", 0) == 1 { cubarium_voxel::Topology::Torus } else { base.topology };
    let mut w = World::new(cubarium_voxel::Config { seed, topology, ..base });
    let rained = w.open_with_rain();
    let c = w.config().clone();
    let mut state = seed | 1;
    let mut draw = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n.max(1)
    };
    let print = |w: &World, label: &str| {
        let sha = Sha256::digest(w.save());
        let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
        println!("{label} tick {} water_digest {:016x} save_sha256 {hex}", w.tick(), w.water_digest());
    };
    println!("seed {seed} threads {threads} ticks {ticks} raining {rained} size {}x{}x{} {:?}", c.width, c.height, c.depth, c.topology);
    for t in 0..ticks {
        w.step_with(threads);
        if t % 25 == 24 {
            let (x, z) = (draw(u64::from(c.width)) as i64, draw(u64::from(c.depth)) as u32);
            let v = w.view();
            let top = (0..c.height).rev().find(|&y| v.material_at(x, y, z).is_solid()).unwrap_or(0);
            if top > 1 {
                w.apply(Command::SetMaterial { x, y: top, z, material: Material::Air });
                w.apply(Command::WithdrawPore { x, y: top - 1, z, volume_m3: 1e-4 });
                w.apply(Command::AddWater { x, y: top, z, volume_m3: 0.5 * c.voxel_volume() });
            }
        }
        if (t + 1) % 100 == 0 || t + 1 == ticks {
            print(&w, "state");
        }
    }
}
