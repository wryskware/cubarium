//! **The grown-world cache** (QUICK-CKPT, 2026-10-22): colonists arrive on a grown world
//! (COLONY-QUICKS), so every colony quick used to grow the same world to the same minute
//! before its colonists came in — 1.5–2.5 h of a ~2 h quick. The first quick that needs
//! the world for a (config file content, seed, minute) grows it and saves it here; every
//! later one loads it and places its colonists at once.
//!
//! - **The key** is the config file's *content* (a stable 64-bit FNV-1a of its bytes), the
//!   founding seed and the sim minute — never the git commit: a code change reuses the
//!   world, and saves by field name (`cubarium_voxel::statecodec`) read across most of them.
//! - **One save path**: [`crate::saved::save`] and [`crate::saved::load`], the staged runs'
//!   layout (`world.bin`, `flora.bin`, `fauna.bin`, `minute`) under `ROOT/KEY/world`.
//! - **Written whole**: into a temporary directory of this process's own beside it, then
//!   renamed into place, so a concurrent quick never reads half a world. When another quick
//!   got there first its world is kept.
//! - **Refused, then regrown**: a save this build cannot read (a schema or positional
//!   refusal, a missing file, a decode panic, a minute that is not the key's) is a
//!   [`Lookup::Refused`]; the caller grows the world and [`Cache::store`]s it with
//!   `replace`, which moves the refused one aside before renaming the new one in.

use std::path::{Path, PathBuf};

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, Founder};
use cubarium_voxel_flora::Flora;

use crate::saved::{self, Saved};

/// What the cache holds for a key.
pub enum Lookup {
    /// The grown world, its animals driven again ([`saved::load`]).
    Loaded(Saved),
    /// Nothing saved for this key yet.
    Missing,
    /// A save this build refuses, and why.
    Refused(String),
}

/// One key's place in the cache.
#[derive(Clone, Debug)]
pub struct Cache {
    root: PathBuf,
    key: String,
    minute: u64,
}

/// FNV-1a, 64 bits: stable across builds and platforms (unlike `std`'s hasher).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The key's directory name: `<content hash>-seed<seed>-m<minute>`.
pub fn key(config_text: &[u8], seed: u64, minute: u64) -> String {
    format!("{:016x}-seed{seed}-m{minute}", fnv1a(config_text))
}

/// The cache root for a config file: `$CUB_GROWN_CACHE` when set, else
/// `<main checkout>/runs/checkpoints/grown`, the main checkout found from the config file's
/// own repository (a worktree's `.git` file names it), so every worktree's quicks share one
/// cache outside any worktree. `None` when the file is in no repository.
pub fn default_root(config: &Path) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CUB_GROWN_CACHE").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let start = std::fs::canonicalize(config).ok()?;
    let main = start.ancestors().skip(1).find_map(|dir| {
        let git = dir.join(".git");
        if git.is_dir() {
            return Some(dir.to_path_buf());
        }
        // A worktree: `gitdir: <main>/.git/worktrees/<name>`.
        let text = std::fs::read_to_string(&git).ok()?;
        let gitdir = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
        let common = gitdir.parent().filter(|p| p.ends_with("worktrees"))?.parent()?;
        common.parent().map(Path::to_path_buf)
    })?;
    Some(main.join("runs").join("checkpoints").join("grown"))
}

impl Cache {
    /// The cache entry under `root` for this config file's content, seed and minute, grown
    /// today: the key ends `-day<N>` (UTC days since the epoch), so the world regrows from the
    /// current code once a day and ecology changes reach the quicks within a day (code
    /// changes don't change the key otherwise).
    pub fn new(root: impl Into<PathBuf>, config_text: &[u8], seed: u64, minute: u64) -> Cache {
        let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
        Cache::on_day(root, config_text, seed, minute, day)
    }

    /// [`Cache::new`] for a given day number.
    pub fn on_day(root: impl Into<PathBuf>, config_text: &[u8], seed: u64, minute: u64, day: u64) -> Cache {
        Cache { root: root.into(), key: format!("{}-day{day}", key(config_text, seed, minute)), minute }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// The minute the world is grown to.
    pub fn minute(&self) -> u64 {
        self.minute
    }

    /// The save directory a hit loads from.
    pub fn path(&self) -> PathBuf {
        self.root.join(&self.key).join("world")
    }

    /// What is saved for this key. Never panics: a decode panic is a refusal.
    pub fn lookup(&self, policy: &[Founder]) -> Lookup {
        let dir = self.path();
        if !dir.is_dir() {
            return Lookup::Missing;
        }
        let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| saved::load(&dir, policy)));
        match loaded {
            Ok(Ok(s)) if s.minute == self.minute => Lookup::Loaded(s),
            Ok(Ok(s)) => Lookup::Refused(format!("saved at minute {}, the key's is {}", s.minute, self.minute)),
            Ok(Err(why)) => Lookup::Refused(why),
            Err(_) => Lookup::Refused(format!("{}: the load panicked", dir.display())),
        }
    }

    /// Save the grown world under this key, whole: into a temporary directory, then renamed
    /// into place. With `replace` (the entry was refused) the old entry is moved aside first;
    /// without it, an entry another quick wrote meanwhile is kept and this one dropped.
    /// Returns the entry's path.
    pub fn store(&self, world: &World, flora: &Flora, fauna: &Fauna, replace: bool) -> Result<PathBuf, String> {
        let entry = self.root.join(&self.key);
        std::fs::create_dir_all(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
        );
        let tmp = entry.join(format!(".grow-{nonce}"));
        saved::save(&tmp, world, flora, fauna, self.minute)?;
        let dir = self.path();
        let stale = entry.join(format!(".stale-{nonce}"));
        if replace && dir.exists() {
            std::fs::rename(&dir, &stale).map_err(|e| format!("{} -> {}: {e}", dir.display(), stale.display()))?;
        }
        let placed = std::fs::rename(&tmp, &dir);
        let _ = std::fs::remove_dir_all(&stale);
        match placed {
            Ok(()) => {
                self.prune_older_days();
                Ok(dir)
            }
            // Another quick's whole world got there first (a directory rename never
            // replaces a non-empty one): keep it.
            Err(_) if dir.join("minute").is_file() => {
                let _ = std::fs::remove_dir_all(&tmp);
                Ok(dir)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                Err(format!("{} -> {}: {e}", tmp.display(), dir.display()))
            }
        }
    }
}

impl Cache {
    /// Remove this config, seed and minute's entries from other days (a newer world replaces
    /// them; best effort).
    fn prune_older_days(&self) {
        let Some(stem) = self.key.rsplit_once("-day").map(|(stem, _)| format!("{stem}-day")) else { return };
        let Ok(entries) = std::fs::read_dir(&self.root) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name != self.key && name.starts_with(&stem) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Whether the sun is up at `tick` on the world's day clock (the same test as
/// [`World::life_to_dawn_s`]: past sunrise and not yet past sunset).
fn sun_up(world: &World, tick: u64) -> bool {
    let sun = world.config().day.sun(tick, None);
    let day = (sun.set - sun.rise).rem_euclid(1.0);
    (sun.phase - sun.rise).rem_euclid(1.0) <= day
}

/// **The colonists' arrival** (QUICK-CKPT, the coordinator 2026-10-22: a quick placed at
/// minute 180 arrived at night, its colonists slept the whole window and Veilhounds took two):
/// the first dawn at or after sim minute `at_min` — the first whole minute `m >= at_min`
/// whose start has the sun up when the minute before had it down — on the world's own day
/// clock. `world` is at sim minute `now_min` (any minute: its tick maps the others). With
/// the clock off there is no night, and a `local` clock follows the wall, not the sim, so
/// both arrive at `at_min`. Searched over two days at most.
pub fn first_dawn_min(world: &World, now_min: u64, at_min: u64) -> u64 {
    use cubarium_voxel::weather::DayMode;
    let day = &world.config().day;
    if day.mode != DayMode::Cycle {
        return at_min;
    }
    let per_min = crate::staged::TICKS_PER_MIN;
    let tick_at = |m: u64| (world.tick() + m * per_min).checked_sub(now_min * per_min);
    let horizon = at_min + 2 * (day.day_s() / 60.0).ceil() as u64 + 1;
    (at_min.max(1)..=horizon)
        .find(|&m| match (tick_at(m - 1), tick_at(m)) {
            (Some(before), Some(at)) => !sun_up(world, before) && sun_up(world, at),
            _ => false,
        })
        .unwrap_or(at_min)
}
