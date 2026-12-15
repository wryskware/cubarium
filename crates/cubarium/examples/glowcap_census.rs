//! `glowcap_census`: one row per glowcap stand of a saved world, with what bounds its
//! mycelium and caps, what stands on its face and what is drawn over it. Read only: it
//! loads the save, rebuilds the drawn plant cells and writes CSV, JSON and a summary.
//!
//! ```text
//! cargo run --release -p cubarium --example glowcap_census -- --save DIR --out DIR [--config FILE]
//! ```
//!
//! Writes `stands.csv`, `faces.csv`, `config.json` and `summary.txt` into `--out`.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::stand::{Part, Stands};
use cubarium_voxel_fauna::{Food, Founder};
use cubarium_voxel_flora::{FaceLayer, Species};

fn main() -> Result<()> {
    let mut config = PathBuf::from("config/desktop/terrarium-512.toml");
    let mut save = None::<PathBuf>;
    let mut out = None::<PathBuf>;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--config" => config = it.next().context("--config FILE")?.into(),
            "--save" => save = Some(it.next().context("--save DIR")?.into()),
            "--out" => out = Some(it.next().context("--out DIR")?.into()),
            _ => anyhow::bail!("unknown argument {k}"),
        }
    }
    let cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&config)?)?;
    let save = save.context("--save DIR")?;
    let out = out.context("--out DIR")?;
    std::fs::create_dir_all(&out)?;
    let t0 = std::time::Instant::now();
    let prepared = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let (world, flora, fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let load_s = t0.elapsed().as_secs_f64();
    let lib = cubarium::voxel::load_models(&cfg).context("models")?;
    let c = world.config();
    let view = world.view();
    let fv = flora.view();
    let stands_v = fv.stands;
    let n = stands_v.len();

    // The drawn plant cells, as `plant_census` rebuilds them, with each cell's owner.
    let mut drawn = Stands::empty(c.width, c.height, c.depth);
    drawn.track_owners();
    drawn.rebuild_with(&view, fv, &lib);
    let mut trunk = vec![0u32; n];
    let mut crown = vec![0u32; n];
    // Crown cells by column: (y, owner).
    let mut crown_cols: HashMap<(u32, u32), Vec<(u32, usize)>> = HashMap::new();
    for (x, y, z) in drawn.cells() {
        let part = drawn.at(i64::from(x), i64::from(y), z);
        let Some(o) = drawn.owner(i64::from(x), y, z) else { continue };
        if o >= n {
            continue;
        }
        match part {
            Part::Trunk(_) => trunk[o] += 1,
            Part::Crown { .. } => {
                crown[o] += 1;
                crown_cols.entry((x, z)).or_default().push((y, o));
            }
            _ => {}
        }
    }

    let sc = flora.config().species(Species::Glowcap);
    let mut csv = String::from(
        "id,x,y,z,place,wood,wood_cap,wood_frac,box_dead_wood,box_litter,face_dead_wood,face_litter,\
         caps,caps_full,caps_frac,reserve,reserve_full,moisture,light,sky,darkness,roofed,\
         face_plant,face_plant_foliage,face_plant_cured,crown_over,drawn_trunk,drawn_crown,cured,dry_s,last_step_tick\n",
    );
    let mut count = 0usize;
    for (i, s) in stands_v.iter().enumerate() {
        if s.species != Species::Glowcap {
            continue;
        }
        count += 1;
        let site = s.site;
        let (bw, bl) = (fv.dead_wood_in_box(&view, site, sc), fv.litter_in_box(&view, site, sc));
        let wood_cap = sc.wood_capacity(bw + bl);
        let (fw, fl) = fv.ground_at(site).map_or((0.0, 0.0), |g| (g.dead_wood, g.litter));
        let caps_full = sc.alpha * s.wood;
        let reserve_full = sc.reserve_cap * s.wood;
        let sky = view.sky_visibility(i64::from(site.x), site.y, site.z);
        // The first solid voxel above the support, if any (a cave roof or an overhang).
        let roof = (site.y + 1..c.height).find(|&y| view.is_solid(i64::from(site.x), y, site.z));
        let top = fv.stand_in(site, FaceLayer::Plant);
        // The plant (not a glowcap's own cap) with the highest drawn crown cell in this
        // column between the support and the roof.
        let over = crown_cols.get(&(site.x, site.z)).and_then(|cells| {
            cells
                .iter()
                .filter(|&&(y, o)| y > site.y && roof.is_none_or(|r| y < r) && stands_v[o].species != Species::Glowcap)
                .max_by_key(|&&(y, _)| y)
                .map(|&(_, o)| stands_v[o].species.name())
        });
        let frac = |a: f64, b: f64| if b > 0.0 { a / b } else { f64::NAN };
        writeln!(
            csv,
            "{},{},{},{},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            s.id,
            site.x,
            site.y,
            site.z,
            s.place,
            s.wood,
            wood_cap,
            frac(s.wood, wood_cap),
            bw,
            bl,
            fw,
            fl,
            s.foliage,
            caps_full,
            frac(s.foliage, caps_full),
            s.reserve,
            reserve_full,
            s.moisture,
            s.light,
            sky,
            sc.darkness(sky),
            u8::from(roof.is_some()),
            top.map_or("none", |p| p.species.name()),
            top.map_or(0.0, |p| p.foliage),
            top.map_or(0, |p| u8::from(p.cured)),
            over.unwrap_or("none"),
            trunk[i],
            crown[i],
            u8::from(s.cured),
            s.dry_s,
            s.last_step_tick,
        )?;
    }
    std::fs::write(out.join("stands.csv"), csv)?;

    // Faces holding any stand, by top plant, and how many of those hold a glowcap.
    let mut faces: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut k = 0;
    while k < n {
        let site = stands_v[k].site;
        let mut j = k;
        let (mut top, mut glow) = ("none", false);
        while j < n && stands_v[j].site == site {
            let s = &stands_v[j];
            if s.place == FaceLayer::Plant {
                top = s.species.name();
            }
            glow |= s.species == Species::Glowcap;
            j += 1;
        }
        let e = faces.entry(top).or_default();
        e.0 += 1;
        e.1 += u64::from(glow);
        k = j;
    }
    let mut support = 0u64;
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 0..c.height.saturating_sub(1) {
                if view.is_solid(i64::from(x), y, z) && !view.is_solid(i64::from(x), y + 1, z) {
                    support += 1;
                }
            }
        }
    }
    let mut fcsv = String::from("top_plant,faces,with_glowcap\n");
    for (name, (f, g)) in &faces {
        writeln!(fcsv, "{name},{f},{g}")?;
    }
    writeln!(fcsv, "#ground_entries,{},", fv.ground.len())?;
    writeln!(fcsv, "#solid_top_faces,{support},")?;
    std::fs::write(out.join("faces.csv"), fcsv)?;

    let fc = flora.config();
    let json = serde_json::json!({
        "glowcap": sc,
        "plant_clock": {
            "DT_s": cubarium_voxel::DT,
            "step_every": fc.step_every,
            "step_every_2x": fc.step_every_2x,
            "step_every_3x": fc.step_every_3x,
            "plant_slices": fc.plant_slices,
            "step_dt_s_1x": f64::from(fc.step_every) * cubarium_voxel::DT,
        },
        "climate": c.climate,
    });
    std::fs::write(out.join("config.json"), serde_json::to_string_pretty(&json)?)?;

    let led = fauna.view().ledger;
    let g = Founder::Capgnawer.index();
    let cap_tissue = led.eaten_by_founder_food[g][Food::CapTissue.index()];
    let myc = led.eaten_mycelium_by_founder[g];
    let mut sum = String::new();
    writeln!(sum, "save {}", save.display())?;
    writeln!(sum, "world {}x{}x{}, voxel {} m, world tick {}, flora tick {}", c.width, c.height, c.depth, c.voxel_m, world.tick(), fv.tick)?;
    writeln!(sum, "load {load_s:.1} s")?;
    writeln!(sum, "stands {n}, glowcap stands {count}")?;
    writeln!(sum, "faces with any stand {}, ground entries {}, solid top faces {support}", faces.values().map(|v| v.0).sum::<u64>(), fv.ground.len())?;
    writeln!(sum, "fauna ledger (saved with the animal layer; zero if it reset or was re-founded on load):")?;
    writeln!(sum, "  capgnawer eaten CapTissue gross (caps + mycelium) {cap_tissue}")?;
    writeln!(sum, "  capgnawer eaten mycelium {myc}")?;
    writeln!(sum, "  capgnawer eaten caps (CapTissue - mycelium) {}", cap_tissue - myc)?;
    writeln!(sum, "  all founders eaten from glowcap (eaten_by_plant) {}", led.eaten_by_plant[Species::Glowcap.index()])?;
    writeln!(sum, "  all founders eaten mycelium {}", led.eaten_mycelium_by_founder.iter().sum::<f64>())?;
    std::fs::write(out.join("summary.txt"), &sum)?;
    print!("{sum}");
    Ok(())
}
