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
}

/// The installed codecs and the bytes still waiting for theirs.
#[derive(Resource, Default, Clone)]
pub(crate) struct SaveExts {
    codecs: Vec<Arc<dyn SaveExt>>,
    pending: BTreeMap<String, Vec<u8>>,
}

impl Fauna {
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
