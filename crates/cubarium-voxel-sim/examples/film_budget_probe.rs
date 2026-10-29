//! **FILM-BUDGET probe**: where the glassfilm stands and what light it gets, read from saved
//! checkpoints (load only, no stepping). Per checkpoint:
//!
//! - the sun (phase, daylight) and the flora film ledger (cumulative: difference successive
//!   checkpoints for a budget);
//! - the film by where it stands (and the edible film, above the grazing refuge, in water
//!   and on land): under water (eligible), on land-wet ground, and dry split
//!   into too deep (`> film_max_depth_m`), a residue (`0 < d < film_wet_min_depth_m`) and
//!   no water at all;
//! - over the wet-eligible film, film-weighted means of sky, canopy and depth transmission
//!   and their product, the fill (film / capacity), and the instantaneous rates at full
//!   daylight: growth (logistic, mineral-capped), upkeep, and death on the dry classes;
//! - over every column's top support face under standing water, by depth band, the number
//!   of faces, the share holding film, and the mean sky, canopy and depth light: what the
//!   water offers film, held or not.
//!
//! `cargo run --release -p cubarium-voxel-sim --example film_budget_probe -- <ckpt dir>...`
use cubarium_voxel_flora::{FilmWet, film_wet, study::canopy_at};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for dir in &args {
        let saved = cubarium_voxel_sim::saved::load(std::path::Path::new(dir), &[]).expect("load");
        let (world, flora) = (&saved.world, &saved.flora);
        let view = world.view();
        let fv = flora.view();
        let c = fv.config;
        let cfg = view.config;
        let (w, d) = (cfg.width, cfg.depth);
        let area = cfg.voxel_m * cfg.voxel_m;
        let cap = c.film_capacity_per_m2 * area;
        let sun = world.weather().sun();
        let l = fv.ledger;
        println!(
            "== m{} phase {:.3} daylight {:.2} (rise {:.3} set {:.3}); ledger produced {:.4} respired {:.4} to_litter {:.4} consumed {:.4}",
            saved.minute, sun.phase, sun.daylight, sun.rise, sun.set, l.film_produced, l.film_respired, l.film_to_litter, l.film_consumed
        );
        // [under, land, deep, residue, none]: film, sites
        let mut by = [(0.0f64, 0usize); 5];
        let mut edible = [0.0f64; 5];
        let (mut s_sky, mut s_can, mut s_dep, mut s_l, mut s_fill, mut s_f) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let (mut grow, mut grow_uncapped, mut upkeep, mut death) = (0.0, 0.0, 0.0, [0.0f64; 5]);
        let mut fills: Vec<f64> = Vec::new();
        for g in fv.ground.iter().filter(|g| g.film > 0.0) {
            let s = g.site;
            let f = g.film;
            let depth = view.standing_depth_m(i64::from(s.x), s.y, s.z);
            let class = match film_wet(&view, c, i64::from(s.x), s.y, s.z) {
                FilmWet::Under(_) => 0,
                FilmWet::Land => 1,
                FilmWet::Dry if depth > c.film_max_depth_m => 2,
                FilmWet::Dry if depth > 0.0 => 3,
                FilmWet::Dry => 4,
            };
            by[class].0 += f;
            by[class].1 += 1;
            edible[class] += fv.edible_film(g);
            upkeep += c.film_maintenance_per_s * f;
            if class >= 2 {
                death[class] += c.film_dry_death_per_s * f;
            }
            if class == 0 {
                let sky = view.sky_visibility(i64::from(s.x), s.y, s.z);
                let can = canopy_at(&fv, w, d, s, f64::from(s.y));
                let dep = (-c.film_extinction_per_m * depth).exp();
                let light = sky * can * dep;
                s_sky += f * sky;
                s_can += f * can;
                s_dep += f * dep;
                s_l += f * light;
                s_fill += f * (f / cap);
                s_f += f;
                fills.push(f / cap);
                let g0 = c.film_growth_per_s * cubarium_voxel_flora::film_light_response(&c, light) * f * (1.0 - f / cap);
                grow_uncapped += g0.max(0.0);
                grow += g0.max(0.0).min(g.mineral / c.film_n_tissue);
            }
        }
        fills.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| if fills.is_empty() { f64::NAN } else { fills[((fills.len() - 1) as f64 * q) as usize] };
        let names = ["under", "land", "too-deep", "residue", "no-water"];
        let parts: Vec<String> = (0..5).map(|i| format!("{} {:.3}/{}", names[i], by[i].0, by[i].1)).collect();
        println!("  film by place (film/sites): {}", parts.join(", "));
        println!("  edible film (above the grazing refuge): water {:.3} land {:.3}", edible[0], edible[1]);
        if s_f > 0.0 {
            println!(
                "  under-water film-weighted: sky {:.3} canopy {:.3} depth {:.3} light {:.3}; fill mean {:.3} p10 {:.3} p50 {:.3} p90 {:.3} (site cap {cap:.5})",
                s_sky / s_f, s_can / s_f, s_dep / s_f, s_l / s_f, s_fill / s_f, p(0.1), p(0.5), p(0.9)
            );
            println!(
                "  rates /h at full daylight: growth {:.3} (uncapped {:.3}; per film {:.4}/s) upkeep {:.3} (all film) death too-deep {:.3} residue {:.3} no-water {:.3}",
                grow * 3600.0, grow_uncapped * 3600.0, grow / s_f, upkeep * 3600.0, death[2] * 3600.0, death[3] * 3600.0, death[4] * 3600.0
            );
        }
        // Water faces by depth band, whether filmed or not.
        let bands = [0.01, 0.15, 0.3, 0.6, 1.0, 2.0, f64::INFINITY];
        let mut nb = [(0usize, 0usize, 0.0f64, 0.0f64, 0.0f64); 6];
        for z in 0..d {
            for x in 0..i64::from(w) {
                let Some(y) = view.highest_support_in(x, z, 0, cfg.height.saturating_sub(1)) else { continue };
                let dep = view.standing_depth_m(x, y, z);
                if !(dep >= bands[0]) {
                    continue;
                }
                let b = bands.windows(2).position(|r| dep >= r[0] && dep < r[1]).unwrap_or(5);
                let s = cubarium_voxel_flora::Site { x: x as u32, y, z };
                let e = &mut nb[b];
                e.0 += 1;
                if fv.film_at(s) > 0.0 {
                    e.1 += 1;
                }
                e.2 += view.sky_visibility(x, y, z);
                e.3 += canopy_at(&fv, w, d, s, f64::from(y));
                e.4 += (-c.film_extinction_per_m * dep).exp();
            }
        }
        for (i, e) in nb.iter().enumerate() {
            if e.0 == 0 {
                continue;
            }
            let n = e.0 as f64;
            println!(
                "  water faces {:.2}-{:.2} m: n {} filmed {:.2} sky {:.3} canopy {:.3} depth {:.3}",
                bands[i], bands[i + 1], e.0, e.1 as f64 / n, e.2 / n, e.3 / n, e.4 / n
            );
        }
    }
}
