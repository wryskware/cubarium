//! **One safe load** (staged runs, 2026-10-04): reading a saved habitat back and giving
//! its animals their drivers again, in one call every tool uses.
//!
//! Controllers and birth recipes are session state: the fauna snapshot skips them
//! (`Fauna`'s `serde(skip)`), so a layer read back from bytes has bodies with nothing
//! driving them. Every one rests where it stands — no steps, no bites, no burrs — and a
//! birth gets no mind. A 5 h study batch ran for 2 h like that before anyone looked. So
//! no tool decodes the fauna layer itself: [`load`] (a save directory) and [`decode`]
//! (three byte buffers) put every lineage's heuristic back as its birth factory and on
//! every standing founder body ([`crate::habitat::reinstall_heuristics`]), and refuse a
//! save whose lineage was driven by a saved policy unless the caller says it puts that
//! driver back itself.
//!
//! The layout is the studies' (`world.bin`, `flora.bin`, `fauna.bin`, `minute`); the
//! render tools' `world.voxel` is read too. [`save`] writes the studies' layout, whole or
//! not at all (a `.partial` directory renamed into place).

use std::path::Path;

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, Founder, TICK_HZ};
use cubarium_voxel_flora::Flora;

use crate::habitat;

/// A save read back, its animals driven again.
pub struct Saved {
    pub world: World,
    pub flora: Flora,
    pub fauna: Fauna,
    /// The sim minute it was saved at: the `minute` file, else the world's tick.
    pub minute: u64,
}

/// Give a loaded layer its drivers back: every lineage's heuristic as its birth factory
/// and on every standing founder body. `policy` names the lineages the caller drives by
/// a saved policy **after** this (it installs them over the heuristics); a lineage the
/// save records as policy-driven and `policy` does not name is refused — a policy-driven
/// world is never silently put back on the heuristic.
pub fn restore(fauna: &mut Fauna, policy: &[Founder]) -> Result<(), String> {
    for f in Founder::ALL {
        if fauna.policy_driven(f) && !policy.contains(&f) {
            return Err(format!(
                "its {} founders were driven by a saved policy and nothing here puts that policy \
                 back; this tool would run them on the heuristic",
                f.name()
            ));
        }
    }
    habitat::reinstall_heuristics(fauna);
    Ok(())
}

/// **Read an animal layer for a [`crate::Sim`]** (ASTRA-FIX-1 D1): [`Fauna::load`], then the
/// colony layer installed, which reads the colony state the save carries (dropping colonists
/// whose bodies no longer stand). A colony payload that does not read or breaks its rules is
/// an `Err` here, never a panic in
/// [`crate::Sim::new`]; a refusal installs nothing. Other extensions' bytes stay opaque and
/// pending. When the saved world is available, [`decode_fauna_in_world`] also restores
/// scent on its terrain.
pub fn decode_fauna(bytes: &[u8]) -> anyhow::Result<Fauna> {
    install_colony(Fauna::load(bytes)?)
}

/// Read the animal and colony layers with scent ready to sample on the loaded terrain. A
/// layer saved before a lineage existed (SAVE-103) gets it on its arrival roster here
/// ([`crate::arrival::admit_added`]), the one load path that has the world to size it.
pub fn decode_fauna_in_world(bytes: &[u8], world: &World) -> anyhow::Result<Fauna> {
    let mut fauna = install_colony(Fauna::load_in_world(bytes, world)?)?;
    match crate::arrival::admit_added(world, &mut fauna) {
        Ok(admitted) if !admitted.is_empty() => {
            let names: Vec<&str> = admitted.iter().map(|f| f.name()).collect();
            eprintln!("cubarium voxel: an older save; {} join its arrival roster", names.join(" and "));
        }
        Ok(_) => {}
        Err(why) => eprintln!("cubarium voxel: an older save; no new lineage joins its arrival roster: {why}"),
    }
    Ok(fauna)
}

/// SenseField belongs to the coupled schedule. Like colony state it travels in
/// the named animal trailer, including through a bare load/save or clone.
pub(crate) struct AmbientCues;

impl cubarium_voxel_fauna::SaveExt for AmbientCues {
    fn name(&self) -> &'static str { "ambient_cues" }

    fn save(&self, world: &bevy_ecs::world::World) -> Option<Vec<u8>> {
        use cubarium_voxel::statecodec::encode;
        if let Some(field) = world.get_resource::<crate::SenseField>() {
            return Some(encode(&field.0.snapshot()));
        }
        world.get_resource::<cubarium_voxel_fauna::SavedSenses>().map(encode)
    }

    fn load(&self, world: &mut bevy_ecs::world::World, bytes: &[u8]) -> anyhow::Result<()> {
        let saved: cubarium_voxel_fauna::SavedSenses = cubarium_voxel::statecodec::decode(bytes)?;
        world.insert_resource(saved);
        Ok(())
    }
}

fn install_colony(mut fauna: Fauna) -> anyhow::Result<Fauna> {
    install_layers(&mut fauna)?;
    Ok(fauna)
}

/// The colony layer and the ambient cues' save extension on `fauna`, as a decoded layer gets
/// them ([`decode_fauna`]); either already there is kept. A re-founded layer
/// ([`crate::refound`]) gets them the same way.
pub(crate) fn install_layers(fauna: &mut Fauna) -> anyhow::Result<()> {
    cubarium_voxel_colony::install(fauna).map_err(|e| e.context("the animal layer's colony state"))?;
    if !fauna.has_save_ext("ambient_cues") {
        fauna.install_save_ext(std::sync::Arc::new(AmbientCues))?;
    }
    Ok(())
}

/// Decode three layers and [`restore`] the animals' drivers.
pub fn decode(world: &[u8], flora: &[u8], fauna: &[u8], policy: &[Founder]) -> Result<(World, Flora, Fauna), String> {
    let world = World::load(world).map_err(|e| format!("world: {e:#}"))?;
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(flora, &world).map_err(|e| format!("flora: {e:#}"))?;
    let mut fauna = decode_fauna_in_world(fauna, &world).map_err(|e| format!("fauna: {e:#}"))?;
    restore(&mut fauna, policy)?;
    Ok((world, flora, fauna))
}

/// Read a save directory and [`restore`] its animals' drivers.
pub fn load(dir: &Path, policy: &[Founder]) -> Result<Saved, String> {
    let read = |n: &str| std::fs::read(dir.join(n)).map_err(|e| format!("{}: {e}", dir.join(n).display()));
    let world_file = if dir.join("world.bin").is_file() { "world.bin" } else { "world.voxel" };
    let (world, flora, fauna) =
        decode(&read(world_file)?, &read("flora.bin")?, &read("fauna.bin")?, policy).map_err(|e| format!("{}: {e}", dir.display()))?;
    let minute = match std::fs::read_to_string(dir.join("minute")) {
        Ok(text) => text.trim().parse().map_err(|e| format!("{}/minute: {e}", dir.display()))?,
        Err(_) => world.tick() / (60 * u64::from(TICK_HZ)),
    };
    Ok(Saved { world, flora, fauna, minute })
}

/// **The animal summary's file** in the studies' layout ([`crate::refound::AnimalSummary`]):
/// read only when the animal layer cannot be ([`load_refounding`]).
pub const SUMMARY_FILE: &str = "animals.json";

/// **[`load`], re-founding animals this build cannot read** ([`crate::refound`]): a save whose
/// animal layer is this build's schema loads exactly as [`load`] loads it, and the report is
/// none. Any other animal head (another named schema, a positional file, none) loads the land,
/// water and plants as saved and re-founds the animals on a fresh layer of `fresh` (this
/// build's animal config) from the save's [`SUMMARY_FILE`] (a missing or unreadable one: none),
/// the colony read apart from the old file; then [`restore`] as [`load`] does. Land or plants
/// that do not read still refuse. Reads only; the save is not written.
pub fn load_refounding(dir: &Path, policy: &[Founder], fresh: &cubarium_voxel_fauna::FaunaConfig) -> Result<(Saved, Option<crate::refound::Refounded>), String> {
    use cubarium_voxel::statecodec::{Head, head};
    let read = |n: &str| std::fs::read(dir.join(n)).map_err(|e| format!("{}: {e}", dir.join(n).display()));
    let fauna_file = read("fauna.bin")?;
    let fauna_bytes = cubarium_voxel::savefile::decompress(&fauna_file).map_err(|e| format!("{}/fauna.bin: {e:#}", dir.display()))?;
    if head(&fauna_bytes) == Some(Head::Named(cubarium_voxel_fauna::SCHEMA)) {
        return load(dir, policy).map(|saved| (saved, None));
    }
    let world_file = if dir.join("world.bin").is_file() { "world.bin" } else { "world.voxel" };
    let world = World::load(&read(world_file)?).map_err(|e| format!("{}: world: {e:#}", dir.display()))?;
    let mut flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin")?, &world)
        .map_err(|e| format!("{}: flora: {e:#}", dir.display()))?;
    let summary = std::fs::read(dir.join(SUMMARY_FILE)).ok().and_then(|b| match crate::refound::AnimalSummary::from_json(&b) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("{}/{SUMMARY_FILE}: {e}", dir.display());
            None
        }
    });
    let mut fauna = Fauna::new(fresh.clone());
    let plan = crate::refound::Refounding::read(&fauna_bytes, summary, None, world.tick());
    let report = crate::refound::refound(&world, &mut flora, &mut fauna, plan);
    restore(&mut fauna, policy)?;
    let minute = match std::fs::read_to_string(dir.join("minute")) {
        Ok(text) => text.trim().parse().map_err(|e| format!("{}/minute: {e}", dir.display()))?,
        Err(_) => world.tick() / (60 * u64::from(TICK_HZ)),
    };
    Ok((Saved { world, flora, fauna, minute }, Some(report)))
}

/// Write a save directory: the three layers, the minute and the animal summary
/// ([`SUMMARY_FILE`]), into `DIR.partial` first and renamed over `DIR`, so a run cut off
/// mid-write never leaves half a save.
pub fn save(dir: &Path, world: &World, flora: &Flora, fauna: &Fauna, minute: u64) -> Result<(), String> {
    let mut partial = dir.as_os_str().to_owned();
    partial.push(".partial");
    let partial = std::path::PathBuf::from(partial);
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    let put = |name: &str, bytes: &[u8]| std::fs::write(partial.join(name), bytes).map_err(|e| format!("{}: {e}", partial.join(name).display()));
    put("world.bin", &cubarium_voxel::savefile::compress(&world.save()))?;
    put("flora.bin", &cubarium_voxel::savefile::compress(&cubarium_voxel_flora::snapshot::encode(flora)))?;
    put("fauna.bin", &cubarium_voxel::savefile::compress(&fauna.save()))?;
    put("minute", minute.to_string().as_bytes())?;
    put(SUMMARY_FILE, &crate::refound::AnimalSummary::of(fauna).to_json())?;
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::rename(&partial, dir).map_err(|e| format!("{} -> {}: {e}", partial.display(), dir.display()))
}

/// **Every animal is driven**: a controller on every founder body and a birth factory for
/// every lineage with a body standing. The reason it fails, when it does.
pub fn driven(fauna: &Fauna) -> Result<(), String> {
    let v = fauna.view();
    let mut idle = [0usize; Founder::COUNT];
    let mut present = [false; Founder::COUNT];
    for a in v.animals {
        let Some(f) = a.founder else { continue };
        present[f.index()] = true;
        if !fauna.has_controller(a.id) {
            idle[f.index()] += 1;
        }
    }
    let mut why = Vec::new();
    for f in Founder::ALL {
        if idle[f.index()] > 0 {
            why.push(format!("{} {} bodies have no controller", idle[f.index()], f.name()));
        }
        if present[f.index()] && !fauna.has_founder_factory(f) {
            why.push(format!("{} has no birth factory", f.name()));
        }
    }
    if why.is_empty() { Ok(()) } else { Err(why.join("; ")) }
}
