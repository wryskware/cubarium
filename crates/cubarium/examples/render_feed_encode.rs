//! `render_feed_encode` (RENDER-FEED, RF-ENCODE): times the end state's CPU side on a save.
//! A measurement, not a check.
//!
//! ```text
//! cargo run --release -p cubarium --example render_feed_encode -- --save DIR \
//!     [--config config/desktop/terrarium.toml] [--set 'k = v']... [--dry 60] [--rain 60] \
//!     [--threads 10] [--csv OUT.csv] [--keep-rain] [--serial] [--vine-tiles] [--whole-steps] [--check-flora] [--phases]
//!     [--full-walk] [--check-encode] [--check-film] [--jitter]
//! ```
//!
//! Loads an app save as `render_delta_count` does (the app's sim settings), ends its rain
//! event (unless `--keep-rain`), then:
//! - **install:** the producer's whole lanes (`FieldFeed::reset_from`), the scene
//!   (`SnapshotCopier::fill_scene`) and the encoder's whole packet (`Encoder::whole_snapshot`);
//! - **dry:** `--dry` ticks; **shower:** the tick after a forced shower
//!   (`force_rain(RainMode::Shower)`); **rain:** `--rain` more ticks. A tick whose world
//!   tick is a multiple of 40 (a plant step) is its own phase, **plant**.
//!
//! Every tick: the session's post (`fill_scene` with the producer, on a pool of `--threads`:
//! the producer's part is `feed fields`) and the encoder (`encode_snapshot`), as the hosted
//! app will run them, one version a tick. Output: CSV, one row a tick, and a summary on
//! stdout: median and p95 per phase of each time and list size.
//!
//! STEP3-FLORA: per tick also the stand equality checks the encoder made (`#stand compares`),
//! the post's flora description (`flora changes` ms; the stand indices it names, `-1` when
//! whole) and, with `--check-flora`, whether the previous snapshot brought forward by the
//! description alone is the new one (stands but their drink receipt, ground but its
//! fragmentation clock); the mismatches are counted on stdout. `--phases` writes the
//! encoder's pack-timer laps and counts to stderr, a line a tick.
//!
//! STEP3-ENCODE: per tick also whether the instances took the sparse walk, the stands it
//! visited (listed, dependants, fades due), the slots it sent and the vine voxels it judged
//! again when the tiles moved locally. `--full-walk` turns the sparse walk off (the encoder as
//! before). `--check-flora` also counts, per tick, the vine tiles that differ from the cover's
//! whole redraw and whether the fine list is a scan's. `--check-encode` runs a second encoder
//! walking every stand beside the first, on the same records, and counts the ticks whose
//! packets differ.
//!
//! MARKS: `--check-film` runs a second encoder whose mark pass visits every moving film mark
//! every version (the walk before the film's schedule), on the same records, and counts the
//! ticks whose packets differ. `--jitter` moves the frame clock by an uneven pattern (0 to
//! 0.6 s a version, and 20 s every 50th: a film step of 1) instead of 1/20 s a tick, as a
//! hosted app's versions fall.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::voxel::encode::{Encoded, Encoder};
use cubarium::sink::gpu::voxel::feed::FieldFeed;
use cubarium::sink::gpu::pack_timer;
use cubarium::sink::gpu::voxel::snapshot::flora_changes::{FloraReader, FloraSince, StandChanges};
use cubarium::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium::voxel::VoxelConfig;
use cubarium_voxel_flora::{Ground, Stand};

/// `--check-flora`: a snapshot's stands and ground, to bring forward by the next description.
struct Held {
    stands: Vec<Stand>,
    ground: Vec<Ground>,
}

impl Held {
    fn of(snap: &PackSnapshot) -> Held {
        let (_, f, _) = snap.scene_views();
        Held { stands: f.stands.to_vec(), ground: f.ground.to_vec() }
    }

    /// Bring `self` forward by `c`, re-reading only what `c` names from `snap`; the stands and
    /// ground entries that then differ from `snap`'s (but for the fields the change list does
    /// not list: a stand's drink receipt, a ground entry's fragmentation clock).
    fn follow_wrong(&self, snap: &PackSnapshot, c: &StandChanges) -> (usize, usize) {
        let (_, f, _) = snap.scene_views();
        if c.old_len as usize != self.stands.len() || c.new_len as usize != f.stands.len() {
            return (f.stands.len().max(1), 0);
        }
        let mut stands: Vec<Option<Stand>> = vec![None; f.stands.len()];
        for (i, s) in self.stands.iter().enumerate() {
            if let Some(j) = c.map(i as u32) {
                stands[j as usize] = Some(*s);
            }
        }
        for &j in &c.stands {
            stands[j as usize] = Some(f.stands[j as usize]);
        }
        let same_stand = |a: &Stand, b: &Stand| Stand { water_m3: 0.0, ..*a } == Stand { water_m3: 0.0, ..*b };
        let wrong_stands = stands.iter().zip(f.stands).filter(|(a, b)| a.as_ref().is_none_or(|a| !same_stand(a, b))).count();
        let ground: Vec<Ground> = if c.ground_all {
            f.ground.to_vec()
        } else {
            let mut g = self.ground.clone();
            for &site in &c.ground {
                let at = g.binary_search_by_key(&site, |e| e.site);
                match (f.ground_at(site), at) {
                    (Some(e), Ok(i)) => g[i] = e.clone(),
                    (Some(e), Err(i)) => g.insert(i, e.clone()),
                    (None, Ok(i)) => {
                        g.remove(i);
                    }
                    (None, Err(_)) => {}
                }
            }
            g
        };
        let same_ground = |a: &Ground, b: &Ground| {
            let (mut a, mut b) = (a.clone(), b.clone());
            a.fragmented_s = 0.0;
            b.fragmented_s = 0.0;
            a == b
        };
        let wrong_ground = if ground.len() != f.ground.len() {
            ground.len().abs_diff(f.ground.len()).max(1)
        } else {
            ground.iter().zip(f.ground).filter(|(a, b)| !same_ground(a, b)).count()
        };
        (wrong_stands, wrong_ground)
    }
}

/// One tick's numbers, in [`COLUMNS`] order after the tick and phase.
const COLUMNS: [&str; 33] = [
    "sim_ms",
    "post_ms",
    "feed_ms",
    "terrain_ms",
    "stands_ms",
    "ground_ms",
    "encode_ms",
    "marks_ms",
    "instances_ms",
    "figures_ms",
    // RF-SWITCH 4b: the mark walk's laps, and the process's resident set (MiB).
    "marks_stands_ms",
    "marks_cands_ms",
    "marks_judge_ms",
    "marks_apply_ms",
    "rss_mib",
    "material",
    "water",
    "pore",
    "marks",
    "upserts",
    "removes",
    "rows",
    "shapes",
    "whole_lists",
    // STEP3-FLORA.
    "stand_compares",
    "flora_changes_ms",
    "flora_stands",
    // STEP3-ENCODE.
    "sparse",
    "visited",
    "dependants",
    "due",
    "slot_changes",
    "vine_voxels",
];

fn sizes(p: &Encoded) -> [f64; 9] {
    let lane = |l: &cubarium::sink::gpu::voxel::feed::Lane| if l.whole { l.vals.len() } else { l.cells.len() } as f64;
    let whole = [p.material.whole, p.fields.water.whole, p.fields.pore.whole, p.marks.whole, p.instances_whole].iter().filter(|&&w| w).count();
    [
        lane(&p.material),
        lane(&p.fields.water),
        lane(&p.fields.pore),
        p.marks.cells.len() as f64,
        p.upserts.len() as f64,
        p.removes.len() as f64,
        p.rows.len() as f64,
        p.shapes.len() as f64,
        whole as f64,
    ]
}

fn part(snap: &PackSnapshot, name: &str) -> f64 {
    snap.copy_parts().iter().find(|p| p.0 == name).map_or(0.0, |p| p.1)
}

fn main() -> Result<()> {
    // The post's parts are timed only with the pack laps on.
    if std::env::var("CUBARIUM_PACK_LAPS").as_deref() != Ok("1") {
        bail!("run with CUBARIUM_PACK_LAPS=1 (the post's parts are timed only then)");
    }
    let mut config = PathBuf::from("config/desktop/terrarium.toml");
    let mut set: Vec<String> = Vec::new();
    let mut save: Option<PathBuf> = None;
    let (mut dry, mut rain, mut threads) = (60usize, 60usize, 10usize);
    let mut csv_path = PathBuf::from("render_feed_encode.csv");
    let (mut keep_rain, mut serial, mut check_flora, mut phases) = (false, false, false, false);
    let (mut vine_tiles, mut whole_steps, mut full_walk, mut check_encode) = (false, false, false, false);
    let (mut check_film, mut jitter) = (false, false);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().context("missing value");
        match k.as_str() {
            "--config" => config = v()?.into(),
            "--set" => set.push(v()?),
            "--save" => save = Some(v()?.into()),
            "--dry" => dry = v()?.parse()?,
            "--rain" => rain = v()?.parse()?,
            "--threads" => threads = v()?.parse()?,
            "--csv" => csv_path = v()?.into(),
            "--keep-rain" => keep_rain = true,
            "--serial" => serial = true,
            "--vine-tiles" => vine_tiles = true,
            "--whole-steps" => whole_steps = true,
            "--check-flora" => check_flora = true,
            "--phases" => phases = true,
            "--full-walk" => full_walk = true,
            "--check-encode" => check_encode = true,
            "--check-film" => check_film = true,
            "--jitter" => jitter = true,
            _ => bail!("unknown argument {k}"),
        }
    }
    let save = save.context("--save DIR is required")?;
    let mut table: toml::Table = std::fs::read_to_string(&config)?.parse()?;
    for line in &set {
        let s: toml::Table = line.parse()?;
        for (k, v) in s {
            match (table.get_mut(&k), v) {
                (Some(toml::Value::Table(t)), toml::Value::Table(s)) => t.extend(s),
                (_, v) => {
                    table.insert(k, v);
                }
            }
        }
    }
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    let p = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let mut sim = cubarium_session::create::ready_sim(p.world, p.flora, p.fauna, cfg.sim.sim_config());
    cubarium_session::create::set_water_every(&mut sim, cfg.sim.water_every);
    cubarium_session::create::open_closed_outlet(&mut sim);
    // `--whole-steps`: the plant step whole every clock (`plant_slices = 1`) instead of the
    // save's spread step.
    if whole_steps {
        let mut c = sim.flora().config().clone();
        c.plant_slices = 1;
        sim.flora_mut().set_config_rebinned(c);
    }
    if !keep_rain {
        let ended = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Clear);
        eprintln!("render_feed_encode: rain event ended: {ended}");
    }
    cfg.sim.world = sim.world().view().config.clone();
    let lib = cubarium::voxel::load_models(&cfg).context("the baked models (organisms = models)")?;
    let mut enc = Encoder::new(&cfg, lib)?;
    // `--vine-tiles`: the latticevine as its tile layer, as the app draws it with the vine's
    // textures loaded (`vine_tiles = true` in its preset); off, plain mark cells (the probe's
    // default, as before).
    enc.set_vine_tiles(vine_tiles);
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("feed-{i}")).build()?);
    // RF-SWITCH: the encoder's instance compare runs on the same pool, as in the hosted pack
    // (`--serial` times it on one thread, as before).
    if !serial {
        enc.set_pool(Some(pool.clone()));
    }
    enc.set_sparse(!full_walk);
    // `--check-encode`: the same encoder walking every stand, on the same records.
    let mut twin = match check_encode || check_film {
        true => {
            let mut t = Encoder::new(&cfg, cubarium::voxel::load_models(&cfg).context("the baked models")?)?;
            t.set_vine_tiles(vine_tiles);
            if !serial {
                t.set_pool(Some(pool.clone()));
            }
            t.set_sparse(!check_encode && !full_walk);
            t.set_film_every(check_film);
            Some(t)
        }
        false => None,
    };
    let mut feed = FieldFeed::new(pool);
    let mut copier = SnapshotCopier::new(0);
    let mut snap = PackSnapshot::default();
    // `--jitter`: the frame clock at each tick, by an uneven pattern (module note).
    let start = sim.world().tick();
    let times: Vec<f64> = (0..=(dry + rain + 2) as u64)
        .scan(start as f64 / f64::from(cubarium_voxel::TICK_HZ), |t, i| {
            let dt = [0.05, 0.05, 0.0, 0.1, 0.03, 0.15, 0.05, 0.6, 0.05, 0.05][i as usize % 10];
            let dt = if i % 50 == 49 { 20.0 } else { dt };
            let now = *t;
            *t += dt;
            Some(now)
        })
        .collect();
    let clock = |tick: u64| match jitter {
        true => times[(tick - start) as usize],
        false => tick as f64 / f64::from(cubarium_voxel::TICK_HZ),
    };
    let c = &cfg.sim.world;
    eprintln!("render_feed_encode: {} x {} x {}; tick {}; {threads} threads", c.width, c.height, c.depth, sim.world().tick());

    // Install: the producer reset (its next fill is whole), the scene with the whole
    // lanes, the whole packet.
    {
        let wv = sim.world();
        let view = wv.view();
        let at = Instant::now();
        feed.reset();
        copier.fill_scene(&view, sim.flora().view(), sim.fauna().view(), &mut feed, &mut snap);
        let post_ms = at.elapsed().as_secs_f64() * 1e3;
        let feed_ms = part(&snap, "feed fields");
        let at = Instant::now();
        let p = match twin.as_mut() {
            Some(t) => {
                let (m, f) = snap.take_feed();
                let p = enc.whole(&wv.view(), sim.flora().view(), sim.fauna().view(), f.clone(), clock(wv.tick()));
                t.whole(&wv.view(), sim.flora().view(), sim.fauna().view(), f, clock(wv.tick()));
                drop(m);
                p
            }
            None => enc.whole_snapshot(&mut snap, clock(wv.tick())),
        };
        let encode_ms = at.elapsed().as_secs_f64() * 1e3;
        let z = sizes(&p);
        println!(
            "install: post {post_ms:.1} ms (producer whole {feed_ms:.1} ms), whole encode {encode_ms:.1} ms; material {} water {} pore {} marks {} instances {} rows {} shapes {}",
            z[0], z[1], z[2], z[3], z[4], z[6], z[7]
        );
    }

    let mut csv = std::io::BufWriter::new(std::fs::File::create(&csv_path)?);
    writeln!(csv, "tick,phase,{}", COLUMNS.join(","))?;
    let mut rows: Vec<(&'static str, [f64; 33])> = Vec::new();
    let mut reader = FloraReader::default();
    reader.read(&snap.flora_changes().context("the install's description")?);
    let mut was = check_flora.then(|| Held::of(&snap));
    // Descriptions followed and whole, and the stands and ground entries a follow got wrong.
    let (mut followed, mut whole, mut wrong_stands, mut wrong_ground) = (0usize, 0usize, 0usize, 0usize);
    let (mut wrong_vines, mut wrong_fine, mut wrong_packets) = (0usize, 0usize, 0usize);
    let mut why: std::collections::BTreeMap<String, usize> = Default::default();
    let total = dry + 1 + rain;
    for t in 1..=total {
        if t == dry + 1 {
            let ok = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Shower);
            eprintln!("render_feed_encode: a shower forced before tick {t}: {ok}");
        }
        let at = Instant::now();
        sim.step();
        let sim_ms = at.elapsed().as_secs_f64() * 1e3;
        let wv = sim.world();
        let tick = wv.tick();
        let view = wv.view();
        let at = Instant::now();
        copier.fill_scene(&view, sim.flora().view(), sim.fauna().view(), &mut feed, &mut snap);
        let post_ms = at.elapsed().as_secs_f64() * 1e3;
        let d = snap.flora_changes().context("a filled snapshot")?;
        let flora_stands = match reader.read(&d) {
            FloraSince::Changes(c) => {
                followed += 1;
                if let Some(w) = &was {
                    let (s, g) = w.follow_wrong(&snap, c);
                    wrong_stands += s;
                    wrong_ground += g;
                }
                c.stands.len() as f64
            }
            _ => {
                whole += 1;
                *why.entry(format!("{:?}", d.what.err())).or_default() += 1;
                -1.0
            }
        };
        if check_flora {
            was = Some(Held::of(&snap));
        }
        pack_timer::start();
        let at = Instant::now();
        let (p, encode_ms, laps) = match twin.as_mut() {
            Some(t) => {
                let (m, f) = snap.take_feed();
                let at = Instant::now();
                let p = enc.encode_parts(&snap, m.clone(), f.clone(), clock(tick));
                let ms = at.elapsed().as_secs_f64() * 1e3;
                let laps = pack_timer::phases();
                let q = t.encode_parts(&snap, m, f, clock(tick));
                if let Err(e) = same_packets(&p, &q) {
                    wrong_packets += 1;
                    eprintln!("tick {tick}: the packet differs from the twin encoder's: {e}");
                }
                (p, ms, laps)
            }
            None => {
                let p = enc.encode_snapshot(&mut snap, clock(tick));
                let ms = at.elapsed().as_secs_f64() * 1e3;
                (p, ms, pack_timer::phases())
            }
        };
        if check_flora {
            let (v, f, _) = snap.scene_views();
            let n = enc.vine_mismatches(&v, f);
            if vine_tiles && n > 0 {
                wrong_vines += n;
                eprintln!("tick {tick}: {n} vine tiles differ from the whole redraw");
            }
            let mut scan: Vec<u64> = Vec::new();
            scan.extend(f.stands.iter().filter(|s| {
                s.species == cubarium_voxel_flora::Species::Bloomcrown
                    && cubarium::voxel::fruit::FruitDraw::of(s, f.config.species(s.species))
                        == cubarium::voxel::fruit::FruitDraw::new(cubarium_voxel_flora::CropStage::Ripe, 1.0, 1.0)
            }).map(|s| s.id));
            if enc.fine_bloomcrowns() != &scan[..] {
                wrong_fine += 1;
            }
        }
        let compares = laps.iter().filter(|p| p.0 == "#stand compares").map(|p| p.1).sum::<f64>();
        if phases {
            let laps: Vec<String> = laps.iter().map(|(n, v)| format!("{n} {v:.2}")).collect();
            eprintln!("tick {tick} phases: {}", laps.join(", "));
        }
        let phase = if tick % 40 == 0 {
            "plant"
        } else if t <= dry {
            "dry"
        } else if t == dry + 1 {
            "shower"
        } else {
            "rain"
        };
        let z = sizes(&p);
        let row = [
            sim_ms,
            post_ms,
            part(&snap, "feed fields"),
            part(&snap, "copy terrain"),
            part(&snap, "copy stands"),
            part(&snap, "copy ground"),
            encode_ms,
            p.laps[0],
            p.laps[1],
            p.laps[2],
            p.mark_laps[0],
            p.mark_laps[1],
            p.mark_laps[2],
            p.mark_laps[3],
            cubarium::render_meter::rss_bytes().map_or(0.0, |b| b as f64 / (1u64 << 20) as f64),
            z[0],
            z[1],
            z[2],
            z[3],
            z[4],
            z[5],
            z[6],
            z[7],
            z[8],
            compares,
            part(&snap, "flora changes"),
            flora_stands,
            f64::from(u8::from(p.sparse)),
            (p.visits.listed + p.visits.dependants + p.visits.due) as f64,
            p.visits.dependants as f64,
            p.visits.due as f64,
            p.changes.len() as f64,
            p.vine_voxels.map_or(-1.0, |n| n as f64),
        ];
        writeln!(csv, "{tick},{phase},{}", row.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(","))?;
        eprintln!(
            "tick {tick} {phase}: sim {sim_ms:.0} ms, post {post_ms:.1} ms, encode {encode_ms:.1} ms (marks {:.1}: stands {:.1}, judge {:.1}); water {} pore {} upserts {} marks {}; stand compares {compares}, flora stands {flora_stands}",
            p.laps[0], p.mark_laps[0], p.mark_laps[2], z[1], z[2], z[4], z[3]
        );
        rows.push((phase, row));
    }
    csv.flush()?;
    println!("flora descriptions: followed {followed}, whole {whole} {why:?}");
    if check_flora {
        println!("flora check: stands wrong {wrong_stands}, ground entries wrong {wrong_ground}; vine tiles wrong {wrong_vines}, fine lists wrong {wrong_fine}");
    }
    if check_encode || check_film {
        println!("encode check (full walk {check_encode}, every film mark {check_film}): packets differing {wrong_packets} of {total}");
    }

    println!("phase,stat,{}", COLUMNS.join(","));
    for phase in ["dry", "shower", "rain", "plant"] {
        let of: Vec<&[f64; 33]> = rows.iter().filter(|r| r.0 == phase).map(|r| &r.1).collect();
        if of.is_empty() {
            println!("{phase},none");
            continue;
        }
        for (stat, q) in [("p50", 0.5), ("p95", 0.95), ("max", 1.0)] {
            let vals: Vec<String> = (0..COLUMNS.len())
                .map(|i| {
                    let mut v: Vec<f64> = of.iter().map(|r| r[i]).collect();
                    v.sort_by(f64::total_cmp);
                    let k = ((v.len() - 1) as f64 * q).round() as usize;
                    format!("{:.2}", v[k])
                })
                .collect();
            println!("{phase},{stat},{}", vals.join(","));
        }
        println!("{phase},n,{}", of.len());
    }
    Ok(())
}

/// `--check-encode`: whether two packets carry the same records.
fn same_packets(a: &Encoded, b: &Encoded) -> std::result::Result<(), String> {
    let bytes = |e: &Encoded| bytemuck::cast_slice::<_, u8>(&e.upserts).to_vec();
    let checks = [
        ("upserts", bytes(a) == bytes(b)),
        ("removes", a.removes == b.removes),
        ("slots", a.slots == b.slots),
        ("shapes", a.shapes_from == b.shapes_from && a.shapes == b.shapes),
        ("rows", a.rows == b.rows),
        ("marks", a.marks.cells == b.marks.cells && a.marks.words == b.marks.words && a.marks.whole == b.marks.whole),
        ("styles", a.styles == b.styles),
        ("changes", a.changes == b.changes),
    ];
    let bad: Vec<&str> = checks.iter().filter(|c| !c.1).map(|c| c.0).collect();
    if bad.is_empty() { Ok(()) } else { Err(format!("{bad:?} (upserts {} and {}, marks {} and {})", a.upserts.len(), b.upserts.len(), a.marks.cells.len(), b.marks.cells.len())) }
}
