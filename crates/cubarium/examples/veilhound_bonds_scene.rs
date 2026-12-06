//! `veilhound_bonds_scene`: what a Veilhound's bonds hold, read out of a save or watched round
//! a pairing in a small founded scene (BONDS-SPLIT diagnosis). CPU only; no window, no GPU.
//!
//! ```text
//! # A save: every Veilhound's den, mate, bonds and meeting, the read-out's packs, the dead.
//! cargo run -p cubarium --release --example veilhound_bonds_scene -- --load SAVE_DIR [--minutes M --every E]
//! # A scene: one group founded on a flat world, reported every --every minutes.
//! cargo run -p cubarium --release --example veilhound_bonds_scene -- \
//!     [--config config/desktop/terrarium.toml] [--size 4] [--minutes 30] [--every 1] [--set KEY=VALUE ...]
//! # Either, with the Veilhound's carrier feeding switched (BONDS-CARRIER): --feed-carrier on|off
//! ```
//!
//! With `--load` the save is dumped, then (with `--minutes`) run on and dumped every `--every`
//! minutes. Without it, one group is founded as the founding founds one (`Fauna::found_group`:
//! a mated pair and their grown young, ties at 1.0, one den) on bare soil, no prey, no water,
//! and every `--every` minutes each hound's ties are printed. `--set` passes a parameter
//! override (`fauna.founders.chorister.social.kin_patience_days=1` brings the helpers' pairing
//! forward from ten world days). A line per pairing, den change and meeting is printed as it
//! happens.
//!
//! The tie columns: `peer:kind:strength/class`, where class is how the holder classes the peer
//! through its own slots (`marks::class_of`'s rule: P packmate, N neighbour), and
//! strength is read at the report's tick with its lazy fade.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use cubarium::voxel::load_config;
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::bonds::{BondKind, BondRead, Rules};
use cubarium_voxel_fauna::{Fauna, Founder, MeetPhase, StartingStores, TICK_HZ, social};
use cubarium_voxel_flora::{Flora, Site};
use cubarium_voxel_sim::{Sim, SimConfig};

const VH: Founder = Founder::Chorister;
const GROUND: u32 = 4;

struct Args {
    config: String,
    load: Option<PathBuf>,
    size: Option<usize>,
    minutes: f64,
    every: f64,
    threads: usize,
    sets: Vec<String>,
    feed_carrier: Option<bool>,
}

fn args() -> Result<Args> {
    let mut a = Args { config: "config/desktop/terrarium.toml".into(), load: None, size: None, minutes: 0.0, every: 1.0, threads: 1, sets: Vec::new(), feed_carrier: None };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().with_context(|| format!("{k} VALUE"));
        match k.as_str() {
            "--config" => a.config = val()?,
            "--load" => a.load = Some(PathBuf::from(val()?)),
            "--size" => a.size = Some(val()?.parse()?),
            "--minutes" => a.minutes = val()?.parse()?,
            "--every" => a.every = val()?.parse()?,
            "--threads" => a.threads = val()?.parse()?,
            "--set" => a.sets.push(val()?),
            "--feed-carrier" => a.feed_carrier = Some(match val()?.as_str() {
                "on" => true,
                "off" => false,
                v => bail!("--feed-carrier on|off, not {v}"),
            }),
            _ => bail!("unexpected argument {k}"),
        }
    }
    Ok(a)
}

fn minute(tick: u64) -> f64 {
    tick as f64 / (60.0 * f64::from(TICK_HZ))
}

fn kind(k: BondKind) -> &'static str {
    match k {
        BondKind::Mate => "mate",
        BondKind::Parent => "parent",
        BondKind::Young => "young",
        BondKind::Companion => "comp",
        BondKind::Rival { won: true } => "rival-won",
        BondKind::Rival { won: false } => "rival-lost",
    }
}

/// How the holder classes a peer it holds a live slot for: `marks::class_of`'s rule on the
/// slot as read (a rival a neighbour; a tie at `group_level` a packmate; any weaker a
/// neighbour). A peer with no live slot is a stranger.
fn class_of_read(r: &Rules, b: &BondRead) -> &'static str {
    match b.kind {
        BondKind::Rival { .. } => "N",
        _ if b.strength >= r.social.group_level => "P",
        _ => "N",
    }
}

fn site(s: Option<Site>) -> String {
    s.map_or("none".into(), |s| format!("({},{},{})", s.x, s.y, s.z))
}

/// Every Veilhound's line, the read-out and the Veilhound remains.
fn dump(fauna: &Fauna, world: &World) {
    let view = fauna.view();
    let now = view.tick;
    let v = world.config().voxel_m;
    let wrap = world.config().wrap_m();
    let hounds: Vec<_> = view.animals.iter().filter(|a| a.founder == Some(VH)).collect();
    let out = social::groups(fauna);
    println!("== tick {now} (min {:.2}): {} Veilhounds; packs {} pairs {} loners {:?} strays {:?}", minute(now), hounds.len(), out.groups.len(), out.pairs(), out.loners, out.strays);
    for g in &out.groups {
        println!("   pack {} pairs {:?} grown {:?} dependants {:?}", g.label, g.pairs, g.grown, g.dependants);
    }
    for a in &hounds {
        let Some(r) = Rules::of_body(fauna.config(), a) else { continue };
        let reads = fauna.bonds_of(a.id);
        let mate = reads.iter().find(|b| b.kind == BondKind::Mate).map(|b| b.peer);
        let den = fauna.den_of(a.id);
        let den_m = den.map(|d| {
            let (dx, dz) = wrap.delta((a.pose.x, a.pose.z), ((f64::from(d.x) + 0.5) * v, (f64::from(d.z) + 0.5) * v));
            dx.hypot(dz)
        });
        let kin = fauna.kin_of(a.id).map_or("-".into(), |k| format!("{:?}", k.parents));
        let ties: Vec<String> = reads.iter().map(|b| format!("{}:{}:{:.2}/{}", b.peer, kind(b.kind), b.strength, class_of_read(&r, b))).collect();
        let meet = fauna.hound(a.id).map(|h| h.meet).filter(|m| m.phase != MeetPhase::None);
        let cap = cubarium_voxel_fauna::effective_config(fauna.config(), a).reserve_of(a.body);
        // BONDS-CARRIER: a carrier's term so far and what it has paid, and every hound's stomach
        // (fraction of its capacity) and eating latch.
        let gest = a.reproduction.escrow.map_or("no".into(), |e| format!("yes {} ticks {:.4} paid", e.ticks, e.organic));
        let k = fauna.config().founder(VH).gut.capacity(a.body);
        println!(
            "  #{} {} age {:.0} min{} at ({:.1},{:.1}) {:?} wound {:.2} reserve {:.2} ({:.4}) stomach {:.2} eating {} gest {} den {} ({}) parents {} | {} | meet {}",
            a.id,
            if social::dependent(fauna.config(), a) { "pup" } else { "grown" },
            minute(a.age_ticks),
            fauna.relatedness(a.id, mate.unwrap_or(a.id)).map_or(String::new(), |r| format!(" r-mate {r:.3}")),
            a.pose.x,
            a.pose.z,
            a.state,
            a.wound,
            if cap > 0.0 { a.reserve / cap } else { 0.0 },
            a.reserve,
            if k > 0.0 { a.stomach.organic() / k } else { 0.0 },
            a.eating,
            gest,
            site(den),
            den_m.map_or("-".into(), |m| format!("{m:.1} m off")),
            kin,
            ties.join(" "),
            meet.map_or("none".into(), |m| format!("{:?} with {:?} chased {} fought {}", m.phase, m.rival, m.chased, m.fought)),
        );
    }
    // Den to den distances between distinct dens.
    let mut dens: BTreeMap<(u32, u32, u32), Vec<u64>> = BTreeMap::new();
    for a in &hounds {
        if let Some(d) = fauna.den_of(a.id) {
            dens.entry((d.x, d.y, d.z)).or_default().push(a.id);
        }
    }
    let list: Vec<_> = dens.iter().collect();
    for (i, (da, ha)) in list.iter().enumerate() {
        for (db, hb) in list.iter().skip(i + 1) {
            let (dx, dz) = wrap.delta((f64::from(da.0) * v, f64::from(da.2) * v), (f64::from(db.0) * v, f64::from(db.2) * v));
            println!("   dens {:?} {ha:?} and {:?} {hb:?}: {:.1} m apart", da, db, dx.hypot(dz));
        }
    }
    let l = view.ledger;
    println!(
        "   ledger: meetings {} yields {} chases {} fights {} pairings {} dens_taken {} veilhounds killed by a hound {} | carrier_feeds {} carrier_fed_organic {:.4} gestations opened {} failed {}",
        l.meetings, l.meeting_yields, l.meeting_chases, l.meeting_fights, l.pairings, l.dens_taken,
        l.departed_founder(VH, cubarium_voxel_fauna::Departure::Killed { by: VH }),
        l.carrier_feeds, l.carrier_fed_organic, l.gestations_opened, l.gestations_failed
    );
    for rem in view.remains.iter().filter(|r| r.lineage == Some(VH)) {
        let marks = fauna.fresh_markers_at(VH, rem.site, &world.view());
        println!("   remains of #{} at ({:.1},{:.1}) died min {:.2} {:?}; fresh marks there now by {marks:?}", rem.id, rem.pose.x, rem.pose.z, minute(rem.died_tick), rem.cause);
    }
}

/// One line per change of mate, den or meeting phase since `last`.
fn changes(fauna: &Fauna, last: &mut BTreeMap<u64, (Option<u64>, Option<Site>, MeetPhase, Option<u64>)>) {
    let now = fauna.view().tick;
    for a in fauna.view().animals.iter().filter(|a| a.founder == Some(VH)) {
        let mate = fauna.bonds_of(a.id).iter().find(|b| b.kind == BondKind::Mate).map(|b| b.peer);
        let den = fauna.den_of(a.id);
        let m = fauna.hound(a.id).map(|h| h.meet).unwrap_or_default();
        let cur = (mate, den, m.phase, m.rival);
        let prev = last.insert(a.id, cur);
        if let Some(p) = prev.filter(|p| *p != cur) {
            if p.0 != cur.0 {
                println!("min {:.2}: #{} mate {:?} -> {:?}", minute(now), a.id, p.0, cur.0);
            }
            if p.1 != cur.1 {
                println!("min {:.2}: #{} den {} -> {}", minute(now), a.id, site(p.1), site(cur.1));
            }
            if (p.2, p.3) != (cur.2, cur.3) {
                println!("min {:.2}: #{} meeting {:?} {:?} -> {:?} {:?}", minute(now), a.id, p.2, p.3, cur.2, cur.3);
            }
        }
    }
}

/// BONDS-CARRIER: `--feed-carrier on|off` sets the Veilhound's `pack.tactics.feed_carrier`.
fn feed_carrier(fauna: &mut Fauna, on: Option<bool>) -> Result<()> {
    let Some(on) = on else { return Ok(()) };
    let mut c = fauna.config().clone();
    c.founders[VH.index()].pack.as_mut().context("the Veilhound has a pack table")?.tactics.feed_carrier = on;
    fauna.replace_config(c).map_err(anyhow::Error::msg)?;
    println!("pack.tactics.feed_carrier = {on}");
    Ok(())
}

fn run(sim: &mut Sim, minutes: f64, every: f64) {
    let hz = f64::from(TICK_HZ);
    let cap = (minutes * 60.0 * hz).round() as u64;
    let report = ((every * 60.0 * hz).round() as u64).max(1);
    let mut last = BTreeMap::new();
    changes(sim.fauna(), &mut last);
    for t in 1..=cap {
        sim.step();
        changes(sim.fauna(), &mut last);
        if t % report == 0 {
            dump(sim.fauna(), sim.world());
        }
    }
}

fn main() -> Result<()> {
    let args = args()?;
    cubarium_voxel::set_thread_override(args.threads.max(1));
    if let Some(dir) = &args.load {
        let mut s = cubarium_voxel_sim::saved::load(Path::new(dir), &[]).map_err(anyhow::Error::msg)?;
        println!("save {} at minute {}", dir.display(), s.minute);
        feed_carrier(&mut s.fauna, args.feed_carrier)?;
        dump(&s.fauna, &s.world);
        if args.minutes > 0.0 {
            let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(args.threads.max(1)));
            run(&mut sim, args.minutes, args.every);
        }
        return Ok(());
    }
    let cfg = load_config(Path::new(&args.config))?;
    let params = cfg.sim.resolve_sets(&args.sets)?;
    let table = params.fauna.founder(VH).pack.context("the Veilhound has a pack table")?;
    let size = args.size.unwrap_or(table.pack_size);
    ensure!(size > 0, "--size must be positive");
    let base = cfg.sim.world.clone();
    let v = base.voxel_m;
    let (width, depth) = (64u32.max((24.0 / v).ceil() as u32), 16u32.max((16.0 / v).ceil() as u32));
    let c = Config { width, height: 28, depth, ..base };
    let mut world = World::empty(c);
    let mut edits = Vec::new();
    for z in 0..depth {
        for x in 0..width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&edits);
    let flora = Flora::new(params.flora.clone().rescaled_to(v));
    let mut fauna = Fauna::new(params.fauna.clone());
    let den = Site { x: width / 2, y: GROUND, z: depth / 2 };
    let founded = fauna.found_group(&world, den, VH, StartingStores::FULL, 0.0, size);
    ensure!(!founded.is_empty(), "the group could not be founded at {den:?}");
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    feed_carrier(&mut fauna, args.feed_carrier)?;
    println!("one group {founded:?} founded at {den:?} on bare soil {width}x{depth} cells at {v} m; sets {:?}", args.sets);
    dump(&fauna, &world);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(args.threads.max(1)));
    run(&mut sim, if args.minutes > 0.0 { args.minutes } else { 30.0 }, args.every);
    Ok(())
}
