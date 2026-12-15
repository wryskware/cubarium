//! `glowcap_convert`: MYC-SWITCH's one-off converter (`design/glowcap-troops-plan-2026-12-14.md`,
//! "Saves", S3 option A, Wrysk's pick). Deleted in package 5 (MYC-CLEAN).
//!
//! ```text
//! cargo run -p cubarium --example glowcap_convert -- [--in DIR] [--out DIR]
//! ```
//!
//! Reads a **schema 49** save (a copy, never a folder under Wrysk's saves), kills every glowcap
//! stand by the stands' own death path so its mass falls as litter on its face, drops the
//! glowcap seed cohorts to the litter the same way ([`Flora::retire_glowcap_stands`]), founds
//! the mycelium networks by rule 9 ([`Flora::found_mycelium`]) and writes a complete schema 50
//! save to a new folder: the plant layer re-encoded, `meta.json` rewritten for the new plant
//! layer, every other file copied byte for byte. It prints, before and after, the glowcap
//! stands and their kg, the litter, the networks, the three flora books and the save's size by
//! file, checks that mass in is mass out, and loads the result through the game's own load
//! (`cubarium_session::store::load_save`).
//!
//! The 49 plant file is read by retagging its envelope to 50 here, in the converter only: the
//! named state codec reads 49's fields as 50's (the 50 bump changes what a glowcap stand
//! means, not a field), and the game itself refuses 49.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use cubarium_session::store::{self, SaveMeta};
use cubarium_voxel::World;
use cubarium_voxel::statecodec::{Head, head, retag};
use cubarium_voxel_flora::{Flora, Species};

const IN: &str = "/build/scratch/GLOWCAP-TROOPS/saves/w6-day10";
const OUT: &str = "/build/scratch/GLOWCAP-TROOPS/converted/World 6 kept troops";

/// Mass in equals mass out to this share of each currency's stock. The books are sums over
/// some 3 million ground entries and 240 thousand stands in f64: rounding of `n` additions is
/// at most `n · ε ≈ 3e6 · 1.1e-16 ≈ 3e-10` of the total, so 1e-9 is a few times that bound and
/// far under any real leak (one 3 g cap is 4e-5 of the stock).
const TOL: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default)]
struct Read {
    glowcaps: usize,
    glow: [f64; 3],
    cohorts: usize,
    cohort_kg: f64,
    litter: [f64; 3],
    networks: usize,
    myc_faces: usize,
    myc_kg: f64,
    store_kg: f64,
    stock: [f64; 3],
    expected: [f64; 3],
    seeded: [f64; 3],
    heat_out: f64,
}

fn read(f: &Flora) -> Read {
    let v = f.view();
    let e = f.config().species(Species::Glowcap).energy_density;
    let mut r = Read::default();
    for s in v.stands.iter().filter(|s| s.species == Species::Glowcap) {
        r.glowcaps += 1;
        let o = s.material();
        r.glow[0] += o;
        r.glow[1] += s.mineral;
        r.glow[2] += e * o;
    }
    for g in v.ground.iter() {
        r.litter[0] += g.litter;
        r.litter[1] += g.litter_mineral;
        r.litter[2] += g.litter_energy;
        for c in g.seeds.iter().filter(|c| c.species == Species::Glowcap) {
            r.cohorts += 1;
            r.cohort_kg += c.organic;
        }
        if g.myc > 0.0 {
            r.myc_faces += 1;
            r.myc_kg += g.myc;
        }
    }
    for id in v.network_ids() {
        r.networks += 1;
        r.store_kg += v.network(id).map_or(0.0, |n| n.store.organic);
    }
    let l = &v.ledger;
    r.stock = [v.organic(), v.mineral(), v.energy()];
    r.expected = [l.expected_organic(), l.expected_mineral(), l.expected_energy()];
    r.seeded = [l.seeded_organic_in, l.seeded_mineral_in, l.seeded_energy_in];
    r.heat_out = l.heat_out;
    r
}

fn print(label: &str, r: &Read) {
    println!("{label}:");
    println!(
        "  glowcap stands {}: organic {:.3} kg, mineral {:.4} kg, energy {:.3}; glowcap seed cohorts {} ({:.4} kg)",
        r.glowcaps, r.glow[0], r.glow[1], r.glow[2], r.cohorts, r.cohort_kg
    );
    println!("  litter: organic {:.3} kg, mineral {:.4} kg, energy {:.3}", r.litter[0], r.litter[1], r.litter[2]);
    println!(
        "  networks {}: mycelium {:.4} kg on {} faces, stores {:.4} kg",
        r.networks, r.myc_kg, r.myc_faces, r.store_kg
    );
    for (k, name) in ["organic", "mineral", "energy"].into_iter().enumerate() {
        println!(
            "  book {name}: stock {:.6}, expected {:.6}, residual {:.3e}",
            r.stock[k], r.expected[k], r.stock[k] - r.expected[k]
        );
    }
}

fn sizes(dir: &Path) -> Result<Vec<(String, u64)>> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().map_or(0, |m| m.len())))
        .collect();
    out.sort();
    Ok(out)
}

fn print_sizes(label: &str, dir: &Path) -> Result<()> {
    let s = sizes(dir)?;
    println!("{label} ({}):", dir.display());
    for (name, n) in &s {
        println!("  {name:<24} {n:>12} bytes");
    }
    println!("  {:<24} {:>12} bytes", "total", s.iter().map(|e| e.1).sum::<u64>());
    Ok(())
}

fn expand(path: &Path) -> Result<Vec<u8>> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(cubarium_voxel::savefile::decompress(&raw)?.into_owned())
}

/// Never Wrysk's own saves (AGENTS.md hard limit 5).
fn refuse_wrysks_saves(p: &Path) -> Result<()> {
    let s = p.to_string_lossy();
    ensure!(!s.contains("app_userdata/Cubarium") && !s.contains("godot/app_userdata"), "refusing a path among Wrysk's saves: {s}");
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut input, mut output) = (PathBuf::from(IN), PathBuf::from(OUT));
    while let Some(a) = args.next() {
        match a.as_str() {
            "--in" => input = PathBuf::from(args.next().context("--in DIR")?),
            "--out" => output = PathBuf::from(args.next().context("--out DIR")?),
            other => bail!("unknown argument {other}"),
        }
    }
    refuse_wrysks_saves(&input)?;
    refuse_wrysks_saves(&output)?;
    ensure!(!output.exists() || std::fs::read_dir(&output)?.next().is_none(), "{} exists and is not empty", output.display());
    let t0 = std::time::Instant::now();

    let meta = store::read_meta(&input)?;
    ensure!(meta.schema.flora == 49, "the input's plant layer is schema {}, not 49", meta.schema.flora);
    let tick = meta.tick;
    let world_file = input.join(format!("world-{tick}.voxel"));
    let (flora_file, fauna_file) = store::layer_files(&input, tick);

    let world = World::load(&expand(&world_file)?).context("the world")?;
    let flora_bytes = expand(&flora_file)?;
    match head(&flora_bytes) {
        Some(Head::Named(49)) => {}
        other => bail!("the plant file is not a schema 49 envelope: {other:?}"),
    }
    let flora_bytes = retag(&flora_bytes, cubarium_voxel_flora::snapshot::SCHEMA).context("retag the plant envelope")?;
    let mut flora = cubarium_voxel_flora::snapshot::decode_in_world(&flora_bytes, &world).context("the plant layer")?;
    drop(flora_bytes);
    let fauna = cubarium_voxel_sim::saved::decode_fauna_in_world(&expand(&fauna_file)?, &world).context("the animal layer")?;
    println!("read tick {tick} (day {}, {}) in {:.1} s", meta.day, meta.time_of_day, t0.elapsed().as_secs_f64());

    let before = read(&flora);
    print("before", &before);

    let t = std::time::Instant::now();
    let retired = flora.retire_glowcap_stands(&world);
    let mid = read(&flora);
    let founded = flora.found_mycelium(&world);
    let after = read(&flora);
    println!(
        "retired {} glowcap stands ({:.3} kg organic) and {} seed cohorts ({:.4} kg) to the litter; founded {founded} networks; {:.1} s",
        retired.stands,
        retired.stand_mass.organic,
        retired.cohorts,
        retired.cohort_mass.organic,
        t.elapsed().as_secs_f64()
    );
    print("after", &after);

    // ---- mass in = mass out
    // The retirement only moves mass: stock unchanged in organic and mineral; energy over the
    // litter's cap leaves as heat_out. Founding adds exactly what it books seeded_*_in.
    let scale = |k: usize| after.stock[k].abs().max(1.0);
    ensure!(after.glowcaps == 0 && after.cohorts == 0, "glowcap stands or cohorts left");
    for k in 0..2 {
        let moved = mid.stock[k] - before.stock[k];
        ensure!(moved.abs() <= TOL * scale(k), "currency {k}: the retirement changed the stock by {moved:e}");
    }
    let heat = mid.heat_out - before.heat_out;
    let moved_e = mid.stock[2] - before.stock[2] + heat;
    ensure!(moved_e.abs() <= TOL * scale(2), "energy: the retirement changed stock + heat by {moved_e:e}");
    let litter_gain = mid.litter[0] - before.litter[0];
    let dropped = before.glow[0] + before.cohort_kg;
    ensure!((litter_gain - dropped).abs() <= TOL * scale(0), "litter gained {litter_gain} kg for {dropped} kg dropped");
    for k in 0..3 {
        let added = after.stock[k] - mid.stock[k];
        let booked = after.seeded[k] - mid.seeded[k];
        ensure!((added - booked).abs() <= TOL * scale(k), "currency {k}: founding added {added} but booked {booked}");
        let (r0, r1) = (before.stock[k] - before.expected[k], after.stock[k] - after.expected[k]);
        ensure!((r1 - r0).abs() <= TOL * scale(k), "currency {k}: residual moved {r0:e} -> {r1:e}");
    }
    println!(
        "mass: litter +{litter_gain:.4} kg for {dropped:.4} kg of stands and spores; {heat:.4} energy over the litter cap to heat; founded +{:.4} kg booked seeded; residuals unchanged within {TOL:e} of stock",
        after.stock[0] - mid.stock[0]
    );

    // ---- write the schema 50 save
    std::fs::create_dir_all(&output)?;
    let new_flora = output.join(flora_file.file_name().expect("a file"));
    for e in std::fs::read_dir(&input)?.flatten() {
        let name = e.file_name();
        let p = e.path();
        if !p.is_file() || name == "meta.json" || p == flora_file {
            continue;
        }
        std::fs::copy(&p, output.join(&name)).with_context(|| format!("copy {}", p.display()))?;
    }
    let bytes = cubarium_voxel::savefile::compress(&cubarium_voxel_flora::snapshot::encode(&flora));
    ensure!(store::write_whole(&output, &new_flora, &bytes), "write {}", new_flora.display());
    let mut new_meta = SaveMeta::of(&world, &flora, &fauna);
    new_meta.saved_unix_s = meta.saved_unix_s;
    ensure!(store::write_whole(&output, &output.join(store::META_FILE), &serde_json::to_vec_pretty(&new_meta)?), "write meta.json");
    println!("meta: schema {:?} -> {:?}; glowcap stands {:?} -> {:?}", meta.schema, new_meta.schema,
        meta.plants.iter().find(|p| p.0 == "glowcap").map(|p| p.1), new_meta.plants.iter().find(|p| p.0 == "glowcap").map(|p| p.1));
    print_sizes("save before", &input)?;
    print_sizes("save after", &output)?;

    // ---- the game's own load reads it
    drop((world, flora, fauna));
    let t = std::time::Instant::now();
    let loaded = store::load_save(&output).map_err(|e| anyhow::anyhow!("the game's load refused the output: {e:?}"))?;
    let v = loaded.flora.view();
    println!(
        "load_save: ok in {:.1} s: tick {}, {} stands ({} glowcap), {} networks, {} animals",
        t.elapsed().as_secs_f64(),
        loaded.world.tick(),
        v.stands.len(),
        v.stands.iter().filter(|s| s.species == Species::Glowcap).count(),
        v.network_ids().count(),
        loaded.fauna.view().animals.len()
    );
    println!("total {:.1} s", t0.elapsed().as_secs_f64());
    Ok(())
}
