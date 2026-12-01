//! LOAD-EQUAL probe: **a world saved and loaded mid-run steps as the world never saved**, on a
//! real app save and through the app's own save and load.
//!
//! Loads `save=DIR` as the app does (`prepare_loaded`, `create::ready_sim`; CPU water), steps
//! `warm` ticks, then writes the world as the app's save does (`store::save_whole`) into
//! `out=DIR` and loads that save the same way into a second simulation. Both step `ticks` more,
//! and the three layers' saved bytes are compared after every tick; the first tick each layer
//! differs is printed (or `equal`), with the bytes' hashes at the end.
//!
//! ```text
//! load_equal_probe save=DIR out=DIR [threads=8] [warm=5] [ticks=20] [dump=DIR] [sleep=off|wake] [senses=carry]
//! ```
//! With `--hold`, hold one renderer publication across each step of the
//! never-loaded arm. With `sleep=wake`, reset only the running arm's water-sleep history at
//! the checkpoint, as loading the world does. The default (`--no-hook`) leaves the layers unshared.
//! `CUBARIUM_WATER_GPU=off`: the water is the CPU's (the law is the CPU route's).

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use anyhow::Result;
use cubarium_session::{SimParams, create, prepare_loaded, store};
use cubarium_voxel::WaterBackend;
use cubarium_voxel_sim::Sim;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn ready(exec: &SimParams, dir: &std::path::Path, carry: Option<cubarium_voxel_fauna::Senses>) -> Result<Sim> {
    let prepared = prepare_loaded(exec, dir).map_err(anyhow::Error::msg)?;
    // `senses=carry`: the loaded run takes the running one's cue fields and trends instead of
    // its saved cue history (or a freshly settled field for old saves).
    let mut sim = match carry {
        Some(senses) => Sim::new(prepared.world, prepared.flora, prepared.fauna, exec.sim_config(), Some(senses)),
        None => create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config()),
    };
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    sim.world_mut().set_water_backend(WaterBackend::Cpu);
    // `sleep=off`: the water's sleeping columns off in both runs (a load wakes every column, so
    // with sleep on the loaded water steps otherwise; this isolates that).
    if std::env::args().any(|a| a == "sleep=off") {
        let mut s = sim.world().config().water_sleep;
        s.enabled = false;
        sim.world_mut().set_water_sleep(s);
    }
    Ok(sim)
}

type Bytes = [Vec<u8>; 3];

fn bytes(sim: &Sim) -> Bytes {
    let (w, f, a) = sim.layers();
    [w.save(), cubarium_voxel_flora::snapshot::encode(f), a.save()]
}

fn hash(b: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let save = PathBuf::from(arg(&args, "save").expect("save=DIR"));
    let out = PathBuf::from(arg(&args, "out").expect("out=DIR"));
    let get = |k: &str, d: u64| arg(&args, k).map_or(d, |s| s.parse::<u64>().expect(k));
    let threads = get("threads", 8) as usize;
    let (warm, ticks) = (get("warm", 5), get("ticks", 20));

    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let mut a = ready(&exec, &save, None)?;
    let hold = args.iter().any(|a| a == "--hold");
    let mut publication = cubarium_voxel_flora::RenderCover::default();
    let mut step = |sim: &mut Sim| {
        let reader = hold.then(|| (publication.read(sim.flora()), sim.flora().shared_burrs(), sim.fauna().render_inputs()));
        sim.step();
        drop(reader);
    };
    for _ in 0..warm {
        step(&mut a);
    }
    let (w, f, fa) = a.layers();
    store::save_whole(&out, w, f, &fa.clone_for_save())?;
    if arg(&args, "sleep").as_deref() == Some("wake") {
        let config = a.world().config().water_sleep;
        a.world_mut().set_water_sleep(config);
    }
    for e in std::fs::read_dir(&out)? {
        let e = e?;
        println!("saved {}: {} bytes", e.file_name().to_string_lossy(), e.metadata()?.len());
    }
    let carry = args.iter().any(|a| a == "senses=carry").then(|| a.senses().cloned()).flatten();
    let mut b = ready(&exec, &out, carry)?;
    println!("saved and loaded at tick {}; {threads} threads", a.world().tick());
    // The load's cover indexing (LOAD-EQUAL): one index entry per covered face, and the
    // blooms regrouped over the same faces, once per load.
    let cover = b.layers().1.view().cover;
    println!("the load indexed {} covered faces of {} vines", cover.face_count(), cover.vines().len());
    let names = ["world", "plants", "animals"];
    let mut first: [Option<u64>; 3] = [None; 3];
    let (mut ba, mut bb) = (bytes(&a), bytes(&b));
    for (k, n) in names.iter().enumerate() {
        println!("after the load, before a tick: {n} {}", if ba[k] == bb[k] { "equal" } else { "differ" });
    }
    // `dump=DIR`: the two layers' bytes before the first tick and after `ticks`, to compare.
    let dump = arg(&args, "dump").map(PathBuf::from);
    if let Some(d) = &dump {
        std::fs::create_dir_all(d)?;
        for (k, n) in names.iter().enumerate() {
            std::fs::write(d.join(format!("{n}-0-never.bin")), &ba[k])?;
            std::fs::write(d.join(format!("{n}-0-loaded.bin")), &bb[k])?;
        }
    }
    for t in 1..=ticks {
        step(&mut a);
        b.step();
        (ba, bb) = (bytes(&a), bytes(&b));
        for k in 0..3 {
            if first[k].is_none() && ba[k] != bb[k] {
                first[k] = Some(t);
                println!("tick {t}: {} differ first", names[k]);
                if k == 0 {
                    let (live, loaded) = (a.world().view(), b.world().view());
                    if let Some((i, (x, y))) = live.free.iter().zip(loaded.free).enumerate()
                        .find(|(_, (x, y))| x.to_bits() != y.to_bits()) {
                        println!("world.free at {:?}: never saved {x:?}, loaded {y:?}", live.config.coords(i));
                    }
                }
            }
        }
    }
    if let Some(d) = &dump {
        for (k, n) in names.iter().enumerate() {
            std::fs::write(d.join(format!("{n}-{ticks}-never.bin")), &ba[k])?;
            std::fs::write(d.join(format!("{n}-{ticks}-loaded.bin")), &bb[k])?;
        }
    }
    for k in 0..3 {
        println!(
            "{}: {} after {ticks} ticks; never saved {:016x}, loaded {:016x}",
            names[k],
            first[k].map_or("equal".to_string(), |t| format!("first differs at tick {t}")),
            hash(&ba[k]),
            hash(&bb[k])
        );
    }
    Ok(())
}
