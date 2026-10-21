//! **Save extensions** (ECS-S9): another crate's state kept in the animal layer's world (a
//! colonist's components on its body's entity, the colony's resources) and saved inside this
//! layer's snapshot, so it travels with the bodies it belongs to through
//! [`Fauna::save`] / [`Fauna::load`] and [`Fauna`]'s `Clone`.
//!
//! The animal layer knows nothing of what an extension holds. An extension is a named codec
//! ([`SaveExt`]) installed on the owner ([`Fauna::install_save_ext`]). A save writes each
//! installed codec's bytes, by name, after the snapshot's envelope; a world with no extension
//! state writes nothing there, so its bytes are what they were before extensions existed. A
//! load keeps every extension's bytes **pending** in the world until its codec is installed,
//! which then reads them; bytes no codec claimed are written back out unchanged, so a tool that
//! loads and saves a world without the colony crate loses nothing.
//!
//! **Lifecycle hooks** (ASTRA-FIX-2): an extension's per-body state lives on the bodies'
//! entities, and resources may name bodies. So the codec is also told when bodies leave
//! ([`SaveExt::departed`]: a death, a removal, a lift — after their entities despawned, at the
//! barrier or the edit's sync point, before any save or clone can see the layer), and when a
//! body is lifted it hands over its state of it ([`SaveExt::lift`]), which a set-down gives
//! back once the body has its entity again ([`SaveExt::reenter`]). A body leaving for good (a
//! death, a removal; never a lift) is shown to the codec once more while its entity still
//! stands ([`SaveExt::leaving`]), so what it held can go to a stock that stays. Each runs
//! serially, with the ids in rising order.
//!
//! **A bare load** (bytes pending, their codec not installed) knows nothing of that state, so it
//! refuses a lift ([`Fauna::lift_body`]: a codec installed while the body is held would read it
//! as gone, and its set-down would come back without it). A body that dies or is removed there
//! leaves its record in the pending bytes, which its codec drops when it installs: what it held
//! goes with it (a colonist's load too — carry is kept only where the colony codec is installed;
//! Astra's Phase C follow-up F2, an accepted exception for tools that step a world bare).

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::Resource;
use bevy_ecs::world::World as EcsWorld;

use crate::Fauna;

/// **One crate's saved state** in the animal layer's world.
pub trait SaveExt: Send + Sync + 'static {
    /// The name its bytes are saved under: unique among extensions, never changed.
    fn name(&self) -> &'static str;
    /// Its state as bytes, or `None` when it holds nothing (then nothing is written).
    fn save(&self, world: &EcsWorld) -> Option<Vec<u8>>;
    /// Read `bytes` (what [`SaveExt::save`] wrote) into `world`, whose bodies' entities exist.
    /// Refuses bytes it cannot read.
    fn load(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()>;
    /// Bodies `ids` (rising) left the layer and their entities are gone, with the components
    /// on them: drop what else of this extension's state they held (a departed colonist's
    /// claims; a claim on a departed animal). A lifted body departs too, and may re-enter.
    fn departed(&self, _world: &mut EcsWorld, _ids: &[u64]) {}
    /// Bodies `ids` (rising) are leaving the layer for good (a death, a removal; never a lift,
    /// which [`SaveExt::lift`] covers): their entities still stand, with the components on
    /// them, and are despawned right after. Hand what they hold to a stock that stays (a
    /// carrier's load set down where it stood); [`SaveExt::departed`] follows.
    fn leaving(&self, _world: &mut EcsWorld, _ids: &[u64]) {}
    /// Bodies `ids` (a lifted body and its riders, rising) are about to leave with a lift:
    /// this extension's state of them, as bytes, for [`SaveExt::reenter`]; `None` when it
    /// holds none. Read only (the lift may still be refused).
    fn lift(&self, _world: &EcsWorld, _ids: &[u64]) -> Option<Vec<u8>> {
        None
    }
    /// What [`SaveExt::lift`] took, back on the bodies, whose entities exist again (a
    /// set-down, a restore, a restore of a copy).
    fn reenter(&self, _world: &mut EcsWorld, _bytes: &[u8]) -> anyhow::Result<()> {
        Ok(())
    }
}

/// [`SaveExt::departed`] on every installed codec, in install order (the structural sync, for
/// the ids whose entities it despawned).
pub(crate) fn departed(world: &mut EcsWorld, ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    let Some(codecs) = world.get_resource::<SaveExts>().map(|e| e.codecs.clone()) else { return };
    for c in codecs {
        c.departed(world, ids);
    }
}

/// [`SaveExt::leaving`] on every installed codec, in install order (the structural sync, for
/// the ids whose entities it is about to despawn that are not being lifted).
pub(crate) fn leaving(world: &mut EcsWorld, ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    let Some(codecs) = world.get_resource::<SaveExts>().map(|e| e.codecs.clone()) else { return };
    for c in codecs {
        c.leaving(world, ids);
    }
}

/// The bodies a [`Fauna::lift_body`] is taking off the world (rising), while its lane runs: their
/// entities go at its sync point, but they are not leaving for good ([`SaveExt::leaving`]).
#[derive(Resource, Default)]
pub(crate) struct Lifting(pub(crate) Vec<u64>);

/// The installed codecs and the bytes still waiting for theirs.
#[derive(Resource, Default, Clone)]
pub(crate) struct SaveExts {
    codecs: Vec<Arc<dyn SaveExt>>,
    pending: BTreeMap<String, Vec<u8>>,
}

impl Fauna {
    /// The names whose saved bytes wait for their codec (a bare load of a world with their
    /// state), in name order.
    pub(crate) fn pending_exts(&self) -> Vec<&str> {
        self.ecs().get_resource::<SaveExts>().map(|e| e.pending.keys().map(String::as_str).collect()).unwrap_or_default()
    }

    /// Install `ext` on this layer, once per name (a second install of the same name does
    /// nothing). Bytes a load left pending under its name are read now; a refusal leaves them
    /// pending and returns the reason.
    pub fn install_save_ext(&mut self, ext: Arc<dyn SaveExt>) -> anyhow::Result<()> {
        let world = self.ecs_mut();
        let mut exts = world.remove_resource::<SaveExts>().unwrap_or_default();
        if exts.codecs.iter().any(|c| c.name() == ext.name()) {
            world.insert_resource(exts);
            return Ok(());
        }
        let out = match exts.pending.get(ext.name()) {
            Some(bytes) => ext.load(world, bytes),
            None => Ok(()),
        };
        if out.is_ok() {
            exts.pending.remove(ext.name());
            exts.codecs.push(ext);
        }
        world.insert_resource(exts);
        out
    }

    /// Whether a codec named `name` is installed.
    pub fn has_save_ext(&self, name: &str) -> bool {
        self.ecs().get_resource::<SaveExts>().is_some_and(|e| e.codecs.iter().any(|c| c.name() == name))
    }

    /// Every extension's bytes, sorted by name: the installed codecs' and the unclaimed pending.
    pub(crate) fn save_exts(&self) -> Vec<(String, Vec<u8>)> {
        let Some(exts) = self.ecs().get_resource::<SaveExts>() else { return Vec::new() };
        let mut out: BTreeMap<String, Vec<u8>> = exts.pending.clone();
        for c in &exts.codecs {
            match c.save(self.ecs()) {
                Some(bytes) => {
                    out.insert(c.name().to_string(), bytes);
                }
                None => {
                    out.remove(c.name());
                }
            }
        }
        out.into_iter().collect()
    }

    /// [`SaveExt::lift`] of every installed codec for `ids`, by name.
    pub(crate) fn lift_exts(&self, ids: &[u64]) -> Vec<(String, Vec<u8>)> {
        let Some(exts) = self.ecs().get_resource::<SaveExts>() else { return Vec::new() };
        exts.codecs.iter().filter_map(|c| c.lift(self.ecs(), ids).map(|b| (c.name().to_string(), b))).collect()
    }

    /// What [`Fauna::lift_exts`] took, back through each named codec's [`SaveExt::reenter`]
    /// (a codec this layer does not have is skipped: the state goes with the lift). A codec
    /// that cannot read what it lifted is a bug, so it panics.
    pub(crate) fn reenter_exts(&mut self, blobs: Vec<(String, Vec<u8>)>) {
        if blobs.is_empty() {
            return;
        }
        let Some(codecs) = self.ecs().get_resource::<SaveExts>().map(|e| e.codecs.clone()) else { return };
        for (name, bytes) in blobs {
            if let Some(c) = codecs.iter().find(|c| c.name() == name) {
                c.reenter(self.ecs_mut(), &bytes).unwrap_or_else(|e| panic!("save extension {name} cannot read what it lifted: {e:#}"));
            }
        }
    }

    /// Keep a load's extension bytes pending until their codecs are installed.
    pub(crate) fn set_pending_exts(&mut self, blobs: Vec<(String, Vec<u8>)>) {
        if blobs.is_empty() {
            return;
        }
        let world = self.ecs_mut();
        let mut exts = world.remove_resource::<SaveExts>().unwrap_or_default();
        exts.pending.extend(blobs);
        world.insert_resource(exts);
    }

    /// The `Clone` half: `copy` (a new owner around a copy of this core) gets every extension
    /// this layer has, through its codec's bytes (a codec that cannot read its own bytes is a
    /// bug, so it panics).
    pub(crate) fn clone_exts_into(&self, copy: &mut Fauna) {
        let Some(exts) = self.ecs().get_resource::<SaveExts>() else { return };
        let codecs = exts.codecs.clone();
        let blobs = self.save_exts();
        copy.set_pending_exts(blobs);
        for c in codecs {
            let name = c.name();
            copy.install_save_ext(c).unwrap_or_else(|e| panic!("save extension {name} cannot read its own bytes: {e:#}"));
        }
    }
}
