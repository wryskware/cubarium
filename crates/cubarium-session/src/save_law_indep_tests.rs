//! **SAVE-LAW-TESTS (independent pass), the whole living world through the session's store.**
//!
//! The law (the owner's requirement): a world saved at ANY completed tick, loaded, and stepped
//! on with the same later inputs is byte-equal, tick for tick, on every layer (world with its
//! weather and clocks, plants, animals with the colony's extension) to the same world never
//! saved, at 1, 2 and 8 threads.
//!
//! The oracle is the law itself: one straight run records every layer's saved bytes at every
//! tick; a control run that never saves must end on the same bytes (so recording a save does
//! not move the run); then the straight run's state at EVERY tick of a window is written the
//! way the session writes it (a copy of the layers, `store::save_whole`), resumed the way the
//! session resumes (`prepare_loaded`, `create::ready_sim`, `create::set_water_every`), stepped
//! on with the same inputs and compared with the straight run's bytes at every following tick.
//! Nothing here takes the code's output as an expectation of anything but itself unsaved.
//!
//! The world is a founded small world with every lineage introduced (walkers with route
//! graphs, a Veilhound pack, flyers, gliders), a colony landed, and inputs that land on the
//! save ticks: water added and taken, a forced storm, digs and their immediate reversals, a
//! burst of terrain edits past the journal's bound, plant seeding and an animal removed.

use std::path::{Path, PathBuf};

use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Founder, StartingStores};
use cubarium_voxel_flora::{Command as PlantCommand, Species};
use cubarium_voxel_sim::Sim;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::session::prepare_new;
use crate::{SimParams, WorldSpec, store};

// ------------------------------------------------------------------ scratch and diagnostics

/// A directory of the test's own under the worktree's target (never /tmp), removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/save-law-indep")
            .join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A saved layer read back as a generic named tree, only to name the first differing field.
#[derive(Debug, PartialEq)]
enum Tree {
    Map(Vec<(String, Tree)>),
    Seq(Vec<Tree>),
    Bytes(Vec<u8>),
    Leaf(String),
}

impl<'de> Deserialize<'de> for Tree {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Tree, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Tree;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Tree, E> { Ok(Tree::Leaf(v.to_string())) }
            fn visit_i64<E>(self, v: i64) -> Result<Tree, E> { Ok(Tree::Leaf(v.to_string())) }
            fn visit_u64<E>(self, v: u64) -> Result<Tree, E> { Ok(Tree::Leaf(v.to_string())) }
            fn visit_f32<E>(self, v: f32) -> Result<Tree, E> { Ok(Tree::Leaf(format!("{v:e}f32"))) }
            fn visit_f64<E>(self, v: f64) -> Result<Tree, E> { Ok(Tree::Leaf(format!("{v:e}"))) }
            fn visit_str<E>(self, v: &str) -> Result<Tree, E> { Ok(Tree::Leaf(format!("{v:?}"))) }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<Tree, E> { Ok(Tree::Bytes(v.to_vec())) }
            fn visit_none<E>(self) -> Result<Tree, E> { Ok(Tree::Leaf("none".into())) }
            fn visit_unit<E>(self) -> Result<Tree, E> { Ok(Tree::Leaf("unit".into())) }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Tree, D::Error> { Tree::deserialize(d) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Tree, A::Error> {
                let mut v = Vec::new();
                while let Some(t) = s.next_element::<Tree>()? {
                    v.push(t);
                }
                Ok(Tree::Seq(v))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Tree, A::Error> {
                let mut v = Vec::new();
                while let Some((k, t)) = m.next_entry::<Tree, Tree>()? {
                    let k = match k {
                        Tree::Leaf(s) => s.trim_matches('"').to_string(),
                        other => format!("{other:?}"),
                    };
                    v.push((k, t));
                }
                Ok(Tree::Map(v))
            }
        }
        d.deserialize_any(V)
    }
}

fn first_diff(a: &Tree, b: &Tree, path: &str) -> Option<String> {
    match (a, b) {
        (Tree::Map(x), Tree::Map(y)) => {
            for (k, va) in x {
                match y.iter().find(|(kb, _)| kb == k) {
                    Some((_, vb)) => {
                        if let Some(d) = first_diff(va, vb, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{k} (only on the straight side)")),
                }
            }
            y.iter().find(|(k, _)| !x.iter().any(|(ka, _)| ka == k)).map(|(k, _)| format!("{path}.{k} (only on the resumed side)"))
        }
        (Tree::Seq(x), Tree::Seq(y)) => {
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                if let Some(d) = first_diff(va, vb, &format!("{path}[{i}]")) {
                    return Some(d);
                }
            }
            (x.len() != y.len()).then(|| format!("{path}: length {} straight, {} resumed", x.len(), y.len()))
        }
        (Tree::Bytes(x), Tree::Bytes(y)) => (x != y).then(|| {
            let at = x.iter().zip(y).position(|(p, q)| p != q).unwrap_or(x.len().min(y.len()));
            format!("{path}: binary, first differing byte {at} of {} / {}", x.len(), y.len())
        }),
        (x, y) => (x != y).then(|| format!("{path}: {x:?} straight, {y:?} resumed")),
    }
}

/// A saved layer decoded as named trees: the payload, then any trailer (the fauna layer's save
/// extensions, the colony's among them).
fn read(b: &[u8]) -> Option<Vec<Tree>> {
    let (head, mut rest) = cubarium_voxel::statecodec::decode_prefix::<Tree>(b).ok()?;
    let mut out = vec![head];
    while !rest.is_empty() {
        let (t, r) = cubarium_voxel::statecodec::decode_prefix::<Tree>(rest).ok()?;
        out.push(t);
        rest = r;
    }
    Some(out)
}

/// The first field that differs between two decoded layers.
fn tree_diff(a: &[Tree], b: &[Tree]) -> String {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if let Some(d) = first_diff(x, y, if i == 0 { "" } else { "<trailer>" }) {
            return d;
        }
    }
    format!("the decoded trees are equal ({} / {} parts)", a.len(), b.len())
}

/// The first field that differs between two saved layers (named MessagePack).
fn name_diff(want: &[u8], got: &[u8]) -> String {
    match (read(want), read(got)) {
        (Some(a), Some(b)) => tree_diff(&a, &b),
        _ => "undecodable".into(),
    }
}

/// **Diagnostic only** (`CUBARIUM_SAVE_LAW_PROJECT=1`, for the mutation checks): compare the
/// layers projected onto main's field names, without the histories this change added, so a
/// dropped history counts only where it moves the simulation itself, not its own bytes.
fn projected() -> bool {
    std::env::var_os("CUBARIUM_SAVE_LAW_PROJECT").is_some()
}

fn strip(t: &mut Tree, keys: &[&str]) {
    if let Tree::Map(m) = t {
        m.retain(|(k, _)| !keys.contains(&k.as_str()));
    }
}

fn child<'a>(t: &'a mut Tree, key: &str) -> Option<&'a mut Tree> {
    match t {
        Tree::Map(m) => m.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// The added names, as the implementer's own matrix lists them (`matrix.py`'s `added`).
fn project(layer: usize, b: &[u8]) -> Vec<Tree> {
    let mut parts = read(b).expect("a saved layer decodes");
    let head = &mut parts[0];
    strip(head, &["explicit_retired"]);
    match layer {
        0 => {
            if let Some(w) = child(head, "world") {
                strip(w, &["sleep", "wall_clock_s", "water_every", "terrain_log"]);
            }
        }
        2 => {
            strip(head, &["routes", "retain_dust", "empty_routes"]);
            if let Some(f) = child(head, "fauna") {
                strip(f, &["open_air", "ledges"]);
            }
            for trailer in &mut parts[1..] {
                if let Tree::Seq(exts) = trailer {
                    for ext in exts {
                        if let Tree::Seq(pair) = ext
                            && pair.len() == 2
                            && matches!(&pair[0], Tree::Leaf(n) if n.trim_matches('"') == "colony")
                            && let Tree::Bytes(payload) = &pair[1]
                        {
                            let mut colony = read(payload).expect("the colony's document decodes");
                            strip(&mut colony[0], &["pile_next_try"]);
                            pair[1] = Tree::Seq(colony);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    parts
}

// ------------------------------------------------------------------ the world and its inputs

const SIZE: [u32; 3] = [32, 24, 4];

fn spec(dir: &Path, seed: u64, sets: &[&str]) -> WorldSpec {
    let path = dir.join("small.toml");
    std::fs::write(
        &path,
        format!(
            "threads = 1\n\
             [world]\nwidth = {}\nheight = {}\ndepth = {}\nvoxel_m = 0.25\n\
             [world.landform]\npreset = \"default\"\n\
             [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
             [world.climate]\nopening_min_s = 1.0\n\
             [world.founding]\nwater_preroll = \"simulate\"\n",
            SIZE[0], SIZE[1], SIZE[2]
        ),
    )
    .unwrap();
    WorldSpec { config: Some(path), seed: Some(seed), sets: sets.iter().map(|s| s.to_string()).collect(), ..WorldSpec::default() }
}

/// The lineages introduced on top of the founding (three Veilhounds make a pack).
const INTRODUCED: [Founder; 10] = [
    Founder::Lanternjaw,
    Founder::Capgnawer,
    Founder::Loftstrider,
    Founder::RippleSnail,
    Founder::Bellwing,
    Founder::Seedporter,
    Founder::Chorister,
    Founder::Chorister,
    Founder::Chorister,
    Founder::Browser,
];

fn params(threads: usize, water_every: u32) -> SimParams {
    SimParams { threads, water_every, ..SimParams::default() }
}

/// The straight run's start: the same world every call for a seed (founding is deterministic).
fn make(dir: &Path, seed: u64, threads: usize, water_every: u32, sets: &[&str]) -> Sim {
    let s = spec(dir, seed, sets);
    let mut p = prepare_new(&s.sim_params().unwrap(), &s).expect("a small world founds");
    for (k, &founder) in INTRODUCED.iter().enumerate() {
        let x = 2 + (k as i64 * 3) % i64::from(SIZE[0] - 4);
        let z = 1 + (k as u32 * 5) % (SIZE[2] - 2);
        let _ = p.fauna.apply(&p.world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::HUNGRY, heading_rad: 0.9 * k as f64 });
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut p.fauna);
    let exec = params(threads, water_every);
    let mut sim = crate::create::ready_sim(p.world, p.flora, p.fauna, exec.sim_config());
    crate::create::set_water_every(&mut sim, water_every);
    let c = sim.world().config().clone();
    let site = cubarium_voxel_flora::highest_support(&sim.world().view(), 16, 2).expect("ground at the landing");
    let at = [16.5 * c.voxel_m, (f64::from(site.y) + 1.5) * c.voxel_m, 2.5 * c.voxel_m];
    let _ = sim.land(at, Some(3));
    // Loose spoil and no pile: the colony looks for a pile's footprint, finds none in a world
    // four cells deep, and waits out its retry clock (the saves fall between retries).
    cubarium_voxel_sim::colony::place_item(sim.fauna_mut(), cubarium_voxel_sim::colony::Stock::cells(Material::Soil, 2), at).expect("spoil laid");
    sim
}

/// The air cell over the highest support of column (x, z).
fn over(sim: &Sim, x: i64, z: u32) -> Option<u32> {
    cubarium_voxel_flora::highest_support(&sim.world().view(), x, z).map(|s| s.y + 1)
}

/// The inputs after the step that reached `k` ticks past the start, before that tick's save.
/// Every one lands on a save tick of the window.
fn inputs(sim: &mut Sim, k: u64) {
    let c = sim.world().config().clone();
    let v = c.voxel_volume();
    let col = |k: u64| ((3 + 7 * k) % u64::from(SIZE[0])) as i64;
    match k {
        // A storm forced on.
        20 => {
            sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Downpour);
        }
        // A dig and, at once, its reversal (the same tick), then a dig kept a tick and refilled.
        24 | 31 => {
            let x = col(k);
            if let Some(y) = over(sim, x, 2) {
                let was = sim.world().view().material[c.index(x, y - 1, 2)];
                sim.world_mut().apply(WorldCommand::SetMaterial { x, y: y - 1, z: 2, material: Material::Air });
                if k == 24 {
                    sim.world_mut().apply(WorldCommand::SetMaterial { x, y: y - 1, z: 2, material: was });
                }
            }
        }
        32 => {
            let x = col(31);
            if let Some(y) = over(sim, x, 2) {
                sim.world_mut().apply(WorldCommand::SetMaterial { x, y, z: 2, material: Material::Soil });
            }
        }
        // The terrain journal overflows on this tick: a buried cell flipped past the bound.
        45 => {
            let (x, z) = (20, 2);
            let y = over(sim, x, z).expect("ground") - 2;
            let was = sim.world().view().material[c.index(x, y, z)];
            for e in 0..cubarium_voxel::edit_log::TERRAIN_LOG_CAP + 3 {
                let material = if e % 2 == 0 { Material::Air } else { was };
                sim.world_mut().apply(WorldCommand::SetMaterial { x, y, z, material });
            }
        }
        // Seeds, and an animal taken off the world on a save tick.
        52 => sim.with_layers_mut(|world, flora, _| {
            let wood = flora.config().species(Species::Glowcap).wood_max;
            let _ = flora.apply(world, PlantCommand::Seed { x: 9, z: 2, species: Species::Glowcap, wood });
        }),
        58 => {
            let at: Vec<(i64, u32)> = sim.fauna().view().animals.iter().map(|a| (i64::from(a.site.x), a.site.z)).collect();
            sim.with_layers_mut(|world, _, fauna| {
                at.into_iter().any(|(x, z)| fauna.apply(world, FaunaCommand::Remove { x, z }));
            });
        }
        // Water added where the animals walk, and taken.
        _ if k % 9 == 4 => {
            let x = col(k);
            if let Some(y) = over(sim, x, 3) {
                sim.world_mut().apply(WorldCommand::AddWater { x, y, z: 3, volume_m3: 2.5 * v });
            }
        }
        _ if k % 11 == 7 => {
            let x = col(k);
            if let Some(y) = over(sim, x, 3) {
                sim.world_mut().apply(WorldCommand::RemoveWater { x, y, z: 3, volume_m3: 1.5 * v });
            }
        }
        _ => {}
    }
}

type Layers = [Vec<u8>; 3];
const LAYER: [&str; 3] = ["world", "plants", "animals and colony"];

fn bytes(sim: &Sim) -> Layers {
    [sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save()]
}

/// The session's save of a running world: a copy of the layers (`Loop::save`) written whole.
fn save(sim: &Sim, dir: &Path) {
    let (world, flora, fauna) = sim.layers();
    store::save_whole(dir, &world.clone(), &flora.clone(), &fauna.clone_for_save()).expect("the save writes");
}

/// The session's resume (`prepare_loaded`, then `Loop::install`'s `ready_sim` and
/// `set_water_every`), with the run's inputs supplied again: its thread count and its water
/// cadence (a run input from the session's settings, not saved state).
fn resume(dir: &Path, threads: usize, water_every: u32) -> Sim {
    let p = crate::prepare_loaded(&params(threads, water_every), dir).expect("the save loads");
    let mut sim = crate::create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config());
    crate::create::set_water_every(&mut sim, p.exec.water_every);
    sim
}

#[test]
fn save_law_sliced_groundcover_continues_after_a_mid_cycle_save() {
    use cubarium_voxel_flora::{Flora, FloraConfig, Site};

    let scratch = Scratch(PathBuf::from("/build/scratch/GC-READERS")
        .join(format!("field-save-law-{}", std::process::id())));
    std::fs::create_dir_all(&scratch.0).unwrap();
    let mut world = World::empty(cubarium_voxel::Config {
        width: 12, height: 8, depth: 4, voxel_m: 0.25,
        ..Default::default()
    });
    for z in 0..4 {
        for x in 0..12 {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    const PERIOD: u32 = 9;
    const SLICES: u32 = 3;
    let mut flora = Flora::new(FloraConfig {
        groundcover_field: true,
        groundcover_founder_cover: 0.5,
        groundcover_cover_min: 0.0,
        step_every: PERIOD,
        plant_slices: SLICES,
        plant_slice_tile: 1,
        ..FloraConfig::for_voxel_size(0.25)
    });
    for (x, species) in [(8, Species::Springturf), (2, Species::Velvetpad), (4, Species::Springturf)] {
        let wood = flora.config().species(species).wood_max * 0.5;
        assert!(flora.apply(&world, PlantCommand::Seed { x, z: 1, species, wood }));
    }
    let seed_site = Site { x: 4, y: 1, z: 2 };
    assert!(flora.deposit_seeds(seed_site, Species::Springturf, 0.125, 0.0, 0.125));
    let fauna = cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let mut straight = crate::create::ready_sim(world, flora, fauna, params(1, 1).sim_config());
    for _ in 0..PERIOD + 2 {
        straight.step();
    }
    let field = straight.flora().view().field;
    assert!(!field.is_empty() && !field.seeds().is_empty(), "the checkpoint has live cover and seeds");
    let before: Vec<_> = field.sorted().cloned().collect();
    save(&straight, &scratch.0);
    let mut loaded = resume(&scratch.0, 1, 1);
    assert_eq!((loaded.flora().config().step_every, loaded.flora().config().plant_slices), (PERIOD, SLICES));
    for step in 0..=3 * PERIOD {
        let (want, got) = (bytes(&straight), bytes(&loaded));
        for layer in 0..LAYER.len() {
            assert!(
                want[layer] == got[layer],
                "step {step} after load, {} differs: {}",
                LAYER[layer], name_diff(&want[layer], &got[layer]),
            );
        }
        straight.step();
        loaded.step();
    }
    assert_ne!(straight.flora().view().field.sorted().cloned().collect::<Vec<_>>(), before);
}

/// The first layer that differs from the straight run, named, or `None`.
fn differs(want: &Layers, got: &Layers) -> Option<String> {
    if projected() {
        return (0..3).find_map(|l| {
            if want[l] == got[l] {
                return None;
            }
            let (a, b) = (project(l, &want[l]), project(l, &got[l]));
            (a != b).then(|| format!("{} projected onto main's names ({})", LAYER[l], tree_diff(&a, &b)))
        });
    }
    (0..3).find(|&l| want[l] != got[l]).map(|l| format!("{} ({})", LAYER[l], name_diff(&want[l], &got[l])))
}

/// What the straight run did, tick by tick: fixture guards, so a pass is not vacuous.
#[derive(Debug, Default)]
struct Coverage {
    lineages_at_start: Vec<&'static str>,
    colonists_at_start: usize,
    /// Save ticks on which some water column fell asleep, and on which one woke.
    fell_asleep_on: Vec<u64>,
    woke_on: Vec<u64>,
    /// Save ticks on which an animal appeared (birth, hatch) or left (death, removal).
    born_on: Vec<u64>,
    gone_on: Vec<u64>,
    /// Save ticks on which a plant stand appeared or went.
    stands_changed_on: Vec<u64>,
    /// The terrain journal's length at its longest, and the save ticks after an edit.
    journal_max: usize,
    edited_on: Vec<u64>,
    /// Save ticks on which the colony's pile search waited between retries.
    between_retries_on: Vec<u64>,
    last: Option<((u64, u64), Vec<u64>, usize, u64)>,
}

impl Coverage {
    fn snapshot(sim: &Sim) -> ((u64, u64), Vec<u64>, usize, u64) {
        let ids = sim.fauna().view().animals.iter().map(|a| a.id).collect();
        { let st = sim.world().water_sleep_stats(); ((st.sleeps, st.wakes), ids, cubarium_observatory::query::populations(sim.flora(), sim.fauna()).plants.iter().map(|p| p.stands as usize).sum(), sim.world().terrain_version()) }
    }

    fn start(&mut self, sim: &Sim) {
        let mut lineages: Vec<&'static str> = sim.fauna().view().animals.iter().filter_map(|a| a.founder.map(|f| f.name())).collect();
        lineages.sort_unstable();
        lineages.dedup();
        self.lineages_at_start = lineages;
        self.colonists_at_start = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).count();
        self.last = Some(Coverage::snapshot(sim));
    }

    fn tick(&mut self, sim: &Sim, k: u64) {
        let now = Coverage::snapshot(sim);
        let (stats, ids, stands, terrain) = self.last.take().unwrap();
        if now.0 .0 > stats.0 {
            self.fell_asleep_on.push(k);
        }
        if now.0 .1 > stats.1 {
            self.woke_on.push(k);
        }
        if now.1.iter().any(|id| !ids.contains(id)) {
            self.born_on.push(k);
        }
        if ids.iter().any(|id| !now.1.contains(id)) {
            self.gone_on.push(k);
        }
        if now.2 != stands {
            self.stands_changed_on.push(k);
        }
        if now.3 != terrain {
            self.edited_on.push(k);
        }
        self.journal_max = self.journal_max.max(sim.world().solid_log().len());
        if cubarium_voxel_sim::colony::state(sim.fauna()).piles.next_try > sim.world().tick() {
            self.between_retries_on.push(k);
        }
        self.last = Some(now);
    }

    fn assert_reached(&self, tag: &str) {
        for lineage in ["chorister", "bellwing", "loftstrider", "seedporter", "colonist"] {
            assert!(self.lineages_at_start.contains(&lineage), "{tag} fixture: {lineage} bodies in the world ({:?})", self.lineages_at_start);
        }
        assert!(!self.fell_asleep_on.is_empty(), "{tag} fixture: water fell asleep on save ticks");
        assert!(!self.edited_on.is_empty(), "{tag} fixture: terrain edits on save ticks");
        assert!(self.journal_max >= cubarium_voxel::edit_log::TERRAIN_LOG_CAP, "{tag} fixture: the terrain journal reached its bound");
        assert!(!self.between_retries_on.is_empty(), "{tag} fixture: the colony's pile search waited between retries");
        assert!(!self.gone_on.is_empty(), "{tag} fixture: an animal left on a save tick");
    }
}

struct Law {
    seed: u64,
    threads: usize,
    water_every: u32,
    /// Ticks past the start at which the straight run is saved and resumed.
    saves: std::ops::RangeInclusive<u64>,
    /// How far each resumed copy is stepped and compared.
    horizon: u64,
    /// Saves resumed to the end of the run instead.
    long: Vec<u64>,
    /// The thread count the resumed copies step at (the law: the same as the straight run's).
    resumed_threads: usize,
    /// Registry overrides for the founding (`--set PATH=VALUE`).
    sets: &'static [&'static str],
}

/// Run the law; every violation, smallest save tick first: (save k, compared k, what differs).
fn run(law: &Law, tag: &str) -> Vec<(u64, u64, String)> {
    cubarium_voxel_sim::prepare_compute_pool(law.threads.max(law.resumed_threads));
    let scratch = Scratch::new(tag);
    let end = (*law.saves.end() + law.horizon).max(law.long.iter().copied().max().unwrap_or(0) + 1);

    // The straight run, recorded at every tick, saved (copied and written) at every tick of the
    // window; the saves are taken after that tick's inputs.
    let mut straight = make(&scratch.0, law.seed, law.threads, law.water_every, law.sets);
    let t0 = straight.world().tick();
    let mut want = vec![bytes(&straight)];
    let mut seen = Coverage::default();
    seen.start(&straight);
    for k in 1..=end {
        straight.step();
        inputs(&mut straight, k);
        assert_eq!(straight.world().tick(), t0 + k, "one tick a step");
        want.push(bytes(&straight));
        seen.tick(&straight, k);
        if law.saves.contains(&k) || law.long.contains(&k) {
            save(&straight, &scratch.0.join(k.to_string()));
        }
    }
    eprintln!("{tag}: what the save window reached: {seen:?}");
    seen.assert_reached(tag);
    assert!(law.water_every > 1 || !seen.woke_on.is_empty(), "{tag} fixture: water woke on a save tick");
    // The control: the same run never copied, encoded or written before its last tick.
    let mut control = make(&scratch.0, law.seed, law.threads, law.water_every, law.sets);
    for k in 1..=end {
        control.step();
        inputs(&mut control, k);
    }
    assert!(
        differs(&want[end as usize], &bytes(&control)).is_none(),
        "{tag}: saving every tick moved the straight run: {}",
        differs(&want[end as usize], &bytes(&control)).unwrap()
    );

    let mut found = Vec::new();
    let mut points: Vec<u64> = law.saves.clone().chain(law.long.iter().copied()).collect();
    points.sort_unstable();
    points.dedup();
    for s in points {
        let last = if law.long.contains(&s) { end } else { s + law.horizon };
        let mut resumed = resume(&scratch.0.join(s.to_string()), law.resumed_threads, law.water_every);
        if let Some(d) = differs(&want[s as usize], &bytes(&resumed)) {
            found.push((s, s, format!("as loaded: {d}")));
            continue;
        }
        for k in s + 1..=last {
            resumed.step();
            inputs(&mut resumed, k);
            if let Some(d) = differs(&want[k as usize], &bytes(&resumed)) {
                found.push((s, k, d));
                break;
            }
        }
    }
    found
}

fn report(tag: &str, law: &Law, found: &[(u64, u64, String)]) {
    if found.is_empty() {
        return;
    }
    let lines: Vec<String> = found
        .iter()
        .take(12)
        .map(|(s, k, d)| format!("  saved at +{s}, first differs at +{k}: {d}"))
        .collect();
    panic!(
        "{tag}: {} of the resumed copies left the never-saved run (seed {}, {} threads straight, {} resumed, water every {}):\n{}",
        found.len(),
        law.seed,
        law.threads,
        law.resumed_threads,
        law.water_every,
        lines.join("\n")
    );
}

/// The living world saved at every tick of its first 64, each resumed for 8 ticks, and three
/// saves (before the storm, at the dig's refill, right after the journal overflowed) resumed
/// to the end: all equal the never-saved run on every layer at every tick.
fn every_tick(threads: usize) {
    let law = Law { seed: 7, threads, water_every: 1, saves: 1..=64, horizon: 8, long: vec![2, 32, 45], resumed_threads: threads, sets: &[] };
    let tag = format!("every-tick-{threads}");
    report(&tag, &law, &run(&law, &tag));
}

#[test]
fn save_law_every_tick_of_a_living_world_at_1_thread() {
    every_tick(1);
}

#[test]
fn save_law_every_tick_of_a_living_world_at_2_threads() {
    every_tick(2);
}

#[test]
fn save_law_every_tick_of_a_living_world_at_8_threads() {
    every_tick(8);
}

/// Water on a coarse cadence (the lateral and groundwater phases one tick in three): saves at
/// every phase of the cadence resume as never saved.
fn coarse(threads: usize) {
    let law = Law { seed: 7, threads, water_every: 3, saves: 1..=64, horizon: 4, long: vec![], resumed_threads: threads, sets: &[] };
    let tag = format!("coarse-{threads}");
    report(&tag, &law, &run(&law, &tag));
}

#[test]
fn save_law_coarse_water_every_phase_at_1_thread() {
    coarse(1);
}

#[test]
fn save_law_coarse_water_every_phase_at_8_threads() {
    coarse(8);
}

/// **Saved again and again along one resumed line**: saved at +5, loaded, stepped, saved,
/// loaded, stepped... with two saves and loads at +17 and three at +46 with no step between
/// (a load saved at once, loaded again): every tick equals the never-saved run.
fn chained(threads: usize) {
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let scratch = Scratch::new(&format!("chained-{threads}"));
    const END: u64 = 60;
    let chain: &[u64] = &[5, 8, 9, 17, 17, 24, 25, 31, 32, 45, 46, 46, 46, 53];
    let mut straight = make(&scratch.0, 7, threads, 1, &[]);
    let mut want = vec![bytes(&straight)];
    for k in 1..=END {
        straight.step();
        inputs(&mut straight, k);
        want.push(bytes(&straight));
        if k == chain[0] {
            save(&straight, &scratch.0.join("start"));
        }
    }
    let mut line = resume(&scratch.0.join("start"), threads, 1);
    let mut n = 0;
    let mut k = chain[0];
    let mut rest = &chain[1..];
    loop {
        while let Some((&at, tail)) = rest.split_first().filter(|(at, _)| **at == k) {
            n += 1;
            let dir = scratch.0.join(format!("line-{n}"));
            save(&line, &dir);
            line = resume(&dir, threads, 1);
            assert!(differs(&want[at as usize], &bytes(&line)).is_none(), "chained ({threads} threads): save {n} at +{at}, as loaded: {}", differs(&want[at as usize], &bytes(&line)).unwrap());
            rest = tail;
        }
        if k == END {
            break;
        }
        line.step();
        k += 1;
        inputs(&mut line, k);
        if let Some(d) = differs(&want[k as usize], &bytes(&line)) {
            panic!("chained ({threads} threads): after {n} saves along the line, +{k} differs: {d}");
        }
    }
    assert_eq!(n, chain.len() - 1, "every save along the line was taken");
}

#[test]
fn save_law_saved_again_along_one_line_at_1_thread() {
    chained(1);
}

#[test]
fn save_law_saved_again_along_one_line_at_8_threads() {
    chained(8);
}

/// The straight run does not depend on its thread count here (what the crossed test stands on;
/// not the law, which holds per thread count).
#[test]
fn straight_runs_at_1_and_8_threads_compared() {
    cubarium_voxel_sim::prepare_compute_pool(8);
    let scratch = Scratch::new("threads");
    let mut one = make(&scratch.0, 7, 1, 1, &[]);
    let mut eight = make(&scratch.0, 7, 8, 1, &[]);
    for k in 1..=40 {
        one.step();
        eight.step();
        inputs(&mut one, k);
        inputs(&mut eight, k);
        if let Some(d) = differs(&bytes(&one), &bytes(&eight)) {
            panic!("the straight runs at 1 and 8 threads first differ at +{k}: {d}");
        }
    }
}

/// **The walkers' water read held long** (`route_water_every_s` 10 s, so a read stands 200
/// ticks): water poured across their ground between reads, the world saved while their read is
/// stale, and resumed for 200 ticks. The stale read is what the never-saved walkers route by.
#[test]
fn save_law_walkers_on_a_stale_water_read_at_1_thread() {
    let law = Law {
        seed: 7,
        threads: 1,
        water_every: 1,
        saves: 1..=24,
        horizon: 4,
        long: vec![5, 13, 22, 230],
        resumed_threads: 1,
        sets: &["fauna.teachers.route_water_every_s=10"],
    };
    report("stale-read", &law, &run(&law, "stale-read"));
}

/// **Crossed thread counts** (not the law, which holds per thread count): saved from a run at 8
/// threads, resumed at 1. The straight runs at 1 and 8 threads are the same run here
/// (`straight_runs_at_1_and_8_threads_compared`), so the resumed copy must be too.
#[test]
fn save_law_saved_at_8_threads_resumed_at_1() {
    let law = Law { seed: 7, threads: 8, water_every: 1, saves: 1..=32, horizon: 6, long: vec![3, 46, 60], resumed_threads: 1, sets: &[] };
    report("crossed", &law, &run(&law, "crossed"));
}

/// **Cross-version probe** (run by hand in two trees, compared outside): with
/// `CUBARIUM_SAVE_LAW_OUT=DIR CUBARIUM_SAVE_LAW_TREE=base|branch CUBARIUM_SAVE_LAW_THREADS=N`,
/// writes (1) the never-saved run's three layers at +60 and (2) a save of that run at +20
/// (written only by the `base` tree: main's writer), then that save resumed and stepped to +60,
/// its layers written at +21, +30 and +60. Run in the base tree first. The comparison projects
/// the branch's layers onto main's field names: equal for (1) is "no result changes for a world
/// never saved"; equal for (2) is "an old save loads and steps as main does".
#[test]
#[ignore = "cross-version probe, run by hand"]
fn cross_version_probe() {
    let out = PathBuf::from(std::env::var("CUBARIUM_SAVE_LAW_OUT").expect("CUBARIUM_SAVE_LAW_OUT"));
    let tree = std::env::var("CUBARIUM_SAVE_LAW_TREE").expect("CUBARIUM_SAVE_LAW_TREE");
    let threads: usize = std::env::var("CUBARIUM_SAVE_LAW_THREADS").map_or(1, |t| t.parse().unwrap());
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let scratch = Scratch::new("cross");
    let write = |dir: PathBuf, sim: &Sim| {
        std::fs::create_dir_all(&dir).unwrap();
        for (name, b) in ["world", "flora", "fauna"].iter().zip(bytes(sim)) {
            std::fs::write(dir.join(format!("{name}.msgpack")), b).unwrap();
        }
    };
    let here = out.join(format!("{tree}-{threads}"));
    let old = out.join(format!("old-save-{threads}"));
    let mut straight = make(&scratch.0, 7, threads, 1, &[]);
    for k in 1..=60 {
        straight.step();
        inputs(&mut straight, k);
        if k == 20 && tree == "base" {
            let (w, f, a) = straight.layers();
            store::save_whole(&old, w, f, a).unwrap();
        }
    }
    write(here.join("straight-60"), &straight);
    let mut resumed = resume(&old, threads, 1);
    for k in 21..=60 {
        resumed.step();
        inputs(&mut resumed, k);
        if [21, 30, 60].contains(&k) {
            write(here.join(format!("resumed-{k}")), &resumed);
        }
    }
    eprintln!("CROSS {tree} at {threads} threads written to {}", here.display());
}

/// **GC-READERS independent pass: the save law with the ground-cover field on, its plant step
/// spread over slices that divide neither the map nor the plant clock, and the field spreading.**
///
/// Bands of `x` (no tiles) on a 13-wide world cut 5 slices unevenly; a 7-tick plant clock is
/// not a multiple of 5 nor 40. The species' propagule rate is raised and the check period cut
/// so runners and seeds move inside the window (fixture guard: new field records appear after
/// the save). Saved mid-clock and mid-slice, resumed, and compared byte for byte every tick.
#[test]
fn save_law_field_on_uneven_slices_with_spread_saved_mid_clock() {
    use cubarium_voxel_flora::{Flora, FloraConfig};

    let scratch = Scratch::new("gc-field-uneven");
    let (width, depth) = (13u32, 5u32);
    let mut world = World::empty(cubarium_voxel::Config {
        width, height: 8, depth, voxel_m: 0.25,
        ..Default::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    const PERIOD: u32 = 7;
    const SLICES: u32 = 5;
    let mut config = FloraConfig {
        groundcover_field: true,
        groundcover_founder_cover: 0.5,
        groundcover_cover_min: 0.0,
        step_every: PERIOD,
        plant_slices: SLICES,
        plant_slice_tile: 0,
        seed_check_s: 0.5,
        ..FloraConfig::for_voxel_size(0.25)
    };
    for s in [Species::Springturf, Species::Velvetpad, Species::Stonecushion] {
        let sc = config.species_mut(s);
        sc.propagule_rate *= 200.0;
        sc.clonal_share = 0.5;
    }
    assert_eq!(config.spread_slices(), SLICES, "the step is spread over the slices asked");
    let mut flora = Flora::new(config);
    for (x, z, species) in [(1, 1, Species::Springturf), (6, 2, Species::Velvetpad), (11, 3, Species::Springturf), (12, 0, Species::Stonecushion)] {
        let wood = flora.config().species(species).wood_max * 0.8;
        assert!(flora.apply(&world, PlantCommand::Seed { x, z, species, wood }), "founding at {x}");
    }
    let fauna = cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let mut straight = crate::create::ready_sim(world, flora, fauna, params(1, 1).sim_config());
    let save_at = 3 * PERIOD + 4;
    for _ in 0..save_at {
        straight.step();
    }
    let keys = |sim: &Sim| {
        let f = sim.flora().view().field;
        let mut k: Vec<_> = f.sorted().flat_map(|c| c.stocks.iter().map(move |s| (c.site, s.species))).collect();
        k.extend(f.seeds_sorted().map(|d| (d.site, d.species)));
        k
    };
    let at_save = keys(&straight);
    save(&straight, &scratch.0);
    let mut loaded = resume(&scratch.0, 1, 1);
    assert_eq!(
        (loaded.flora().config().step_every, loaded.flora().config().spread_slices(), loaded.flora().config().plant_slice_tile),
        (PERIOD, SLICES, 0),
        "the clock and its slices load as saved",
    );
    let window = 30 * PERIOD;
    for step in 0..=window {
        let (want, got) = (bytes(&straight), bytes(&loaded));
        for layer in 0..LAYER.len() {
            assert!(
                want[layer] == got[layer],
                "tick {} after the load, {} differs: {}",
                step, LAYER[layer], name_diff(&want[layer], &got[layer]),
            );
        }
        straight.step();
        loaded.step();
    }
    let after = keys(&straight);
    assert!(
        after.iter().any(|k| !at_save.contains(k)),
        "fixture: the field spread (a new stock or seed entry) after the save; {} then {}",
        at_save.len(), after.len(),
    );
}
