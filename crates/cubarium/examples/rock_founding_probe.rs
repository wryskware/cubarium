//! ROCK-FOUNDING probe (2026-10-19): where a fresh world's rock pore water sits, and how it
//! moves in the first ticks. Founds `config=` at `seed=` with `World::new` (the generator and
//! `hydrate`, no plants, no animals, no pre-roll), prints the founding inventory and the rock
//! pore water and wall moisture by height above the water table, by rain exposure and near
//! the spring, then steps the water alone `ticks=` ticks (default 1000) and prints them again
//! with the ledger residual.
//!
//! `cargo run --release -p cubarium --example rock_founding_probe -- config=config/desktop/terrarium-wide.toml seed=1 ticks=1000`

use cubarium_voxel::{Material, World};

/// Height bands above the table, metres (cell centre): the last is open above.
const BANDS: [f64; 6] = [0.0, 0.5, 1.0, 2.0, 4.0, 8.0];

#[derive(Default, Clone, Copy)]
struct Acc {
    cells: usize,
    m3: f64,
    aw: f64,
    wet: usize,
    dry: usize,
}

impl Acc {
    fn add(&mut self, m3: f64, aw: f64) {
        self.cells += 1;
        self.m3 += m3;
        self.aw += aw;
        self.wet += usize::from(aw >= 0.4);
        self.dry += usize::from(aw < 0.15);
    }
    fn line(&self, name: &str) -> String {
        let n = self.cells.max(1) as f64;
        format!(
            "{name:>14} cells {:>9} pore {:>9.3} m3 aw {:.3} wet {:.3} dry {:.3}",
            self.cells,
            self.m3,
            self.aw / n,
            self.wet as f64 / n,
            self.dry as f64 / n
        )
    }
}

fn report(w: &World, label: &str) {
    let v = w.view();
    let c = v.config;
    let m = &c.materials;
    let (wd, dd, hd) = (c.width as usize, c.depth as usize, c.height as usize);
    let plane = wd * dd;
    let head = c.aquifer_head_m(v.aquifer_m3);
    let unit = c.voxel_volume();
    // Rain-exposed run tops: per column, the first solid row from the sky down.
    let mut sky_top = vec![u32::MAX; plane];
    for col in 0..plane {
        for y in (0..hd).rev() {
            if v.material[y * plane + col].is_solid() {
                sky_top[col] = y as u32;
                break;
            }
        }
    }
    let spring = v.spring;
    let (mut sat, mut soil) = (Acc::default(), Acc::default());
    let mut band = [Acc::default(); BANDS.len()];
    let mut wall_band = [Acc::default(); BANDS.len()];
    let (mut exposed4, mut wall_exposed4, mut wall_roofed, mut wall_spring) =
        (Acc::default(), Acc::default(), Acc::default(), Acc::default());
    let aw_of = |mat: Material, fill: f64| {
        let (wp, fc) = (m.wilting_point(mat), m.field_capacity(mat));
        if fc <= wp { 0.0 } else { ((fill - wp) / (fc - wp)).max(0.0) }
    };
    for i in 0..v.material.len() {
        let mat = v.material[i];
        let cap = m.pore_capacity(mat);
        if cap <= 0.0 {
            continue;
        }
        let fill = v.pore(i);
        let m3 = fill * cap * unit;
        let aw = aw_of(mat, fill);
        if mat == Material::Soil {
            soil.add(m3, aw);
            continue;
        }
        let (x, y, z) = c.coords(i);
        let h = (f64::from(y) + 0.5) * c.voxel_m - head;
        let col = i % plane;
        let wall = {
            let open = |j: usize| !v.material[j].is_solid();
            let xl = c.index(x as i64 - 1, y, z);
            let xr = c.index(x as i64 + 1, y, z);
            open(xl) || open(xr) || (z > 0 && open(c.index(x as i64, y, z - 1))) || (z + 1 < c.depth && open(c.index(x as i64, y, z + 1)))
        };
        if h < 0.0 {
            sat.add(m3, aw);
            continue;
        }
        let b = BANDS.iter().rposition(|&lo| h >= lo).unwrap_or(0);
        band[b].add(m3, aw);
        // Within 4 rows of a rain-exposed top: its own column's sky top, in the same run.
        let top = sky_top[col];
        let exposed = top != u32::MAX && y <= top && top - y < 4 && (y..=top).all(|yy| v.material[yy as usize * plane + col] == Material::Rock);
        if exposed {
            exposed4.add(m3, aw);
        }
        if wall {
            wall_band[b].add(m3, aw);
            if exposed {
                wall_exposed4.add(m3, aw);
            }
            if top != u32::MAX && y < top && (y + 1..=top).any(|yy| !v.material[yy as usize * plane + col].is_solid()) {
                wall_roofed.add(m3, aw);
            }
            if let Some((sx, sy, sz)) = spring {
                let dx = {
                    let d = (i64::from(x) - i64::from(sx)).rem_euclid(i64::from(c.width));
                    d.min(i64::from(c.width) - d) as f64
                };
                let d = (dx.powi(2) + (f64::from(y) - f64::from(sy)).powi(2) + (f64::from(z) - f64::from(sz)).powi(2)).sqrt() * c.voxel_m;
                if d <= 3.0 {
                    wall_spring.add(m3, aw);
                }
            }
        }
    }
    let l = v.ledger;
    let stored = v.free.iter().sum::<f64>() * unit + w.pore_m3() + v.aquifer_m3;
    println!("== {label}: tick {} head {:.3} m spring {:?}", v.tick, head, spring);
    println!(
        "   free {:.3} pore {:.3} aquifer {:.3} atmosphere {:.3} m3; rain_in {:.4} evap {:.4} transp {:.4} outlet {:.4} reentry {:.4}",
        w.pooled_m3(),
        w.pore_m3(),
        v.aquifer_m3,
        v.atmosphere_m3,
        l.rain_in,
        l.evaporation_out,
        l.transpiration_out,
        l.outlet_out,
        l.reentry_in
    );
    println!(
        "   residual stored {:.3e} m3 (stored {:.6}), atmosphere {:.3e}",
        stored - l.expected_stored(),
        stored,
        v.atmosphere_m3 - l.expected_atmosphere()
    );
    println!("{}", soil.line("soil"));
    println!("{}", sat.line("rock sat"));
    for (k, a) in band.iter().enumerate() {
        println!("{}", a.line(&format!("rock h>={}", BANDS[k])));
    }
    for (k, a) in wall_band.iter().enumerate() {
        println!("{}", a.line(&format!("wall h>={}", BANDS[k])));
    }
    println!("{}", exposed4.line("rock top4"));
    println!("{}", wall_exposed4.line("wall top4"));
    println!("{}", wall_roofed.line("wall roofed"));
    println!("{}", wall_spring.line("wall spring3m"));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k)).map(str::to_string);
    let path = get("config=").unwrap_or_else(|| "config/desktop/terrarium-wide.toml".into());
    let seed: u64 = get("seed=").and_then(|s| s.parse().ok()).unwrap_or(1);
    let ticks: u64 = get("ticks=").and_then(|s| s.parse().ok()).unwrap_or(1000);
    let threads: usize = get("threads=").and_then(|s| s.parse().ok()).unwrap_or(2);
    let cfg = cubarium::voxel::load_config(std::path::Path::new(&path)).expect("config");
    let mut wc = cfg.sim.world;
    wc.seed = seed;
    let t = std::time::Instant::now();
    let mut w = World::new(wc);
    eprintln!("founded in {:.1} s", t.elapsed().as_secs_f64());
    let c = w.config().clone();
    println!(
        "{}x{}x{} voxel {} m; rain_m_per_s {:.3e}; rock K {:.3e} m/s fc {} wp {} cap {}",
        c.width,
        c.height,
        c.depth,
        c.voxel_m,
        c.rain_m_per_s,
        c.materials.conductivity_m_per_s(Material::Rock),
        c.materials.field_capacity(Material::Rock),
        c.materials.wilting_point(Material::Rock),
        c.materials.pore_capacity(Material::Rock),
    );
    report(&w, "founded");
    let t = std::time::Instant::now();
    for k in 0..ticks {
        w.step_with(threads);
        if k + 1 == ticks / 2 {
            eprintln!("half way in {:.1} s", t.elapsed().as_secs_f64());
        }
    }
    eprintln!("{ticks} ticks in {:.1} s", t.elapsed().as_secs_f64());
    report(&w, "stepped");
}
