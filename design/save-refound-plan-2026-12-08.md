---
design_status: proposal
last_reviewed: 2026-12-08
decision_refs: []
---

# Plan: a save whose animals cannot be read loads with the animals re-founded

Implements `design/handoffs/save-refound-handoff-2026-12-08.md`. Plainly: a saved world is land, water,
plants, colony and animals. When this build cannot read the saved animals, the game loads the rest, puts
fresh animals in through the same calls a new world uses to found and arrive animals, and keeps the
colony. No old animal state is read; no migration code is added.

## 1. Today's load paths

**App saves** (a slot folder: `world-N.voxel`, `flora-N.bin`, `fauna-N.bin`, `meta.json`; five
snapshots kept).

- Written by `store::save_voxel_snapshot` (`crates/cubarium-session/src/store.rs:113`): the two layers
  first (`:115-120`), then the world, then `meta.json` (`:127-133`, `SaveMeta::of` `:196`). Old
  snapshots and their layers are pruned by `prune_voxel_snapshots` (`:37`). `save_whole` (`:140`) wraps
  it; the session's save calls it (`crates/cubarium-session/src/session.rs:2572`, `:2603`) into a staging
  folder that `crates/cubarium-godot/src/world_save.rs` renames over the slot.
- Listed by `store::list_saves` (`store.rs:251`), which reads each `meta.json` (`read_meta` `:230`) and
  marks a slot loadable by `SaveMeta::loadable` (`:221`: world readable, flora and fauna schemas equal
  to this build's); otherwise `problem` is `other_version`'s words (`:279`). Godot asks for the listing
  off its thread (`crates/cubarium-godot/src/lib.rs:289` `saves_send`, `:297` `take_saves`;
  `crates/cubarium-godot/src/save_list.rs:53`). The row is drawn in `game/ui/save_slots.gd:252`
  (`_row`): not loadable shows the `Why` label "Made by an older version — can't be loaded." and hides
  Load (`:274-286`). Continue picks the first loadable slot (`game/main.gd:600`).
- Loaded by `Session::load` (`session.rs:1130`) → `ToSim::Load` (`:2301`) → `prepare_loaded_edited`
  (`:1775`) → `store::load_save_metered` (`store.rs:359`) → `create::populate` with
  `StartLayers::Restored` (reinstalls heuristics). Success sends a `loaded` notice (`session.rs:2311`),
  failure `load_failed`; `game/main.gd:2050` and `:2064` show them.
- **The refusals** in `load_save_metered`: from `meta.json`'s schemas before any file is read
  (`store.rs:368-380`: world by `snapshot::reads`, flora and fauna by equality); then from each layer's
  own head (`statecodec::head` via `schema_tag` `:327`): flora `:419`, fauna `:423`. The fauna decoder
  refuses another schema too (`crates/cubarium-voxel-fauna/src/snapshot.rs:441` `decode_over`, the
  `Named(found)` arm). All become `LoadError::OtherVersion { layer, found, expected }` (`store.rs:290`).
- The colony is a save extension inside the fauna file: the envelope is one named MessagePack value,
  then an optional trailer of `(name, bytes)` entries (`snapshot.rs:408-434`, written by
  `encode_with_exts`; read back pending by `decode_over`). The colony's entry is `"colony"`
  (`crates/cubarium-voxel-colony/src/lib.rs:88`), its own schema `COLONY_SCHEMA` 7 (`:124`), read by
  `ColonyCodec::load` (`crates/cubarium-voxel-colony/src/codec.rs:560`) when `install` runs
  (`crates/cubarium-voxel-sim/src/saved.rs:92` `install_colony`). The other entry is `ambient_cues`
  (`saved.rs:72`). So today the colony is lost with the animals.

**Headless tools** (the studies' layout `world.bin`, `flora.bin`, `fauna.bin`, `minute`): `saved::load`
(`saved.rs:108`) → `decode` (`:99`) → `decode_fauna_in_world` (`:66`), refusing like the app. Used by
`voxel_census` (`crates/cubarium/examples/voxel_census.rs:2007`) and the captures. `hosted_capture`
loads app saves through `store::load_save` (`crates/cubarium/examples/hosted_capture/main.rs:357`) and
has `load_without_fauna` (`:342`, chosen at `:1013`): world and plants, a default empty animal layer.
The grown-world cache (`store.rs:487` `load_grown`) goes through `saved::load` as well.

## 2. Design calls

**The summary file.** `animals-N.json` beside `meta.json`, one per snapshot tick N, written with the
layers by `save_voxel_snapshot` and pruned with them (`animals.json` in the studies' layout, written by
`saved::save`). Plain JSON, like `meta.json`: every struct `#[serde(default)]`, unknown fields ignored,
enum-like values stored as strings and read with a fallback. Its `format: 1` is informative and never
refuses. Fields: `format`, `tick`, `fauna_schema` (the schema written beside it); `lineages`, one per
lineage with anything: `name` (the code name, `Founder::name`), `arrival` (`"off"`, `"pending"`,
`"arrived"`), `bodies` (living bodies), `eggs` (a clutch lineage's buried eggs), `heads` (the rimling's
counted heads, the unit its arrival takes), `at` (each body's place, `[x, y, z]` metres rounded to
0.5 m); `colonists`: `id`, `at`, `age_ticks`. Why its own file and not more of `meta.json`: the save list
reads `meta.json` for every slot on every open and should stay small; the summary is read only by a
re-founding load.

**Positions.** Each body's place to 0.5 m, so "near" needs no grid. A re-founding narrows a
body-founded lineage's candidate faces (`habitat::support_sites`) to those within `NEAR_M` (4 m) of any
of its saved places, then runs the lineage's own site rule on that pool. A place with no support face
left in reach (dug away, flooded) simply contributes none. Bodies the narrowed pool cannot take are
placed by the ordinary whole-world pool and counted as "elsewhere" in the report. `NEAR_M` is a
const: it is a load tolerance, not an ecological number. Packs, egg banks, rimlings, the skewgaze's nest
and the tree-guard colonies keep their own site rules (dens, prey, hosts): coarse, as the handoff allows.

**Where the colony lives.** It stays in the fauna file's trailer and is **read apart**: skip the
envelope as one MessagePack value of any shape (`decode_prefix::<IgnoredAny>`, nothing interpreted),
then read the trailer as written. Why not its own file: no save layout change, no other save path to
touch, and saves already written (World 6 kept, fauna 103) keep their colony at once; an own file would
only help saves made after it. A positional (pre-98) fauna file has no such trailer: colony unreadable.

**What ties a colonist to the colony.** Only its animal id: `Colonist { colony }` sits on the body's
entity, and every other colony record names colonists and prey by animal id (claims, reservations,
shunned, op owners, receipts, designation claims, refusals and interruptions, hunt and butcher
designations, hunt-party seats). Colonists have no names; the game calls them "Colonist <id>"
(`game/ui/colony/colony_words.gd:9`). A re-founded layer's ids restart, so old ids would collide with new
bodies. So the colony is **detached**: every reference to an old animal id is released through the
existing `codec::forget` (the path that already drops a colonist whose body is gone), claims on animals
and hunt/butcher designations are dropped, and each colonist's record is kept by its old id. The old id
from the colony record (or the summary) is the stable key; each record binds to the new body placed for
it. Jobs in flight are dropped, as the handoff allows.

**What a colonist carried.** Its `Carry` (and needs, practice, wariness, urge) is in its colony record;
it goes onto the new body, so the stocks keep their one owner. A colonist that gets no new body has its
carry set down loose at its saved place, the existing orphan rule (`codec.rs:576-584`).

**Mismatch detection.** In the list: `meta.json`'s fauna schema against this build's, while world and
flora read. At load: `statecodec::head` of the decompressed fauna bytes (`schema_tag`). Same schema →
today's path, untouched, and a same-schema file that fails to decode is still `Damaged`, never
re-founded. Any other head (another named schema, positional, none) → re-found.

**Which founding calls re-founding makes.** A new module `crates/cubarium-voxel-sim/src/refound.rs`
composes the founding's own steps on a fresh `Fauna` made from this build's animal config (the
session's, as a new world gets; the save's knob settings are inside the unreadable envelope):
1. For each lineage in `Founder::ALL` order (the founding's order, prey before hunters), except the
   colonist lineage: the tree-guard colony by `Fauna::found_colonies` when `colony.found_per_host` is
   on (the founding's per-host call); every other lineage with saved bodies by `habitat::arrive`
   (`habitat.rs:3079`, the arrival's placement, booking and fed stomach), given a `near` list (below).
   Units are the saved count in the lineage's founding unit: bodies; packs of `arrival_bodies()`,
   rounded up; clutches of the founding clutch's eggs from bodies plus eggs, rounded up; rimling heads;
   the skewgaze as one pair. At least one unit when anything was saved.
2. After each `arrive`, the arrival's own follow-up (the nesting lineage's female/male turn, today
   inline in `arrival::check_metered`, `arrival.rs:560-566`), moved into a shared helper both call.
3. `habitat::arrive_fed` is already applied by `arrive`; the roster is opened with `arrival::open`
   (`arrival.rs:362`) using groups and ceilings from the founding's own computation
   (`habitat.rs:1043-1072`, moved into a shared `roster_groups` that `seed_pre_rolled_reserved` also
   calls; `wanted` from `founder_counts()` scaled by `land_scale(land_m2(world, support_sites))`).
4. The colony layer installed as a decoded layer gets it (`saved::install_colony`), then colonists.
"About the same numbers and places" comes from the counts and the narrowed site pool; there is no
second way to make an animal: `arrive` gains an optional `near` and is otherwise unchanged.

**Arrived, not pending.** A lineage with saved bodies is placed now and opened as `Arrived` (the
founding's "life authored onto the map counts as arrived"). A lineage the summary says arrived with zero
bodies opens `Arrived` with none, so an extinct Veilhound stays extinct. A lineage saved as pending, or
absent from the save (rimling and skewgaze in World 6), opens as a new world opens it (pending by
capacity). A name this build no longer has is skipped and listed in the note.

**Saves written before this work.** No `animals-N.json`: re-found from `meta.json`'s `animals` counts with
ordinary placement (no `near`); a count above zero is arrived, zero is opened as a new world opens it.
No `meta.json` either: the roster a new world opens, nothing placed now. Colonists come from the colony
trailer when it reads (its records carry `at`), whatever the summary says.

**Colony unreadable** (trailer missing its envelope boundary, colony schema not 7, or its validation
fails). Load land, water and plants, re-found the animals, and if the save had colonists (summary
colonists, else `meta.json`'s `colonist` count) land a party as a summon does: the landing party knob
(three today), young adults, with its store and provisions, at the first saved colonist's place, else
the readiness check's site. `Sim::land_with` (`crates/cubarium-voxel-sim/src/lib.rs:939`) becomes a thin
call to a layer-level `land_layers` so the re-founding uses the same landing. The note says the colony
was lost. A save that had no colonists gets none; the player summons as usual.

**Land, water or plants unreadable** still refuse, as today, with the layer named in player words:
"this save's land and water (world schema 31; this build reads 30) can't be read; start a fresh
world", likewise "plants". Same `LoadError::OtherVersion`, new `Display` wording.

**The load note.** One line, composed in the session from the `Refounded` report with player labels
(`cubarium_observatory::query::lineage_label`, so the Veilhound is never called by its code name), e.g.:
"This build can't read the saved animals (schema 103; it reads 104), so they were put in fresh near
their old places: 80 littershredder, 21 frondgrazer, 33 capgnawer, 80 ripple-snail, 7 seedporter, 57
colony. Bonds, families, ages, pregnancies and what they had eaten are gone, and the world's totals
moved." Then, as they apply: "Colonists 419, 420, 421 are now 1203, 1204, 1205." / "The colony could not
be read and was lost; a landing party of 3 came down." / "Not in this build, left out: <names>." / "(This
save has no animal summary; counts came from its metadata.)" It reaches the player as a new notice kind
`load_note` sent right after `loaded`; `game/main.gd` adds it to the notice strip as an ordinary
notice. It also goes to stderr.

**The save list.** `SaveMeta` gains `refounds()`: world readable, flora equal, fauna not equal.
`SlotInfo` gains `#[serde(default)] refound: bool`; such a slot is `loadable: true`, `problem: None`.
Godot reads `refound` and marks the row (look call, see section 6); Continue may pick it.

**Tools.** `saved::load`, `saved::decode` and `store::load_save` keep refusing. The switch is explicit:
`saved::load_refounding(dir, policy, &FaunaConfig)` and `store::load_save_metered(.., OnAnimals::Refound)`;
`voxel_census` takes `refound=1` beside `load=` and `hosted_capture` takes `--refound`. Each prints the
report line on stderr. Other tools are unchanged and refuse.

## 3. Invariants

- A same-schema save loads exactly as before: the same three files and `meta.json` read, the same
  decode calls, no re-founding, `animals-N.json` never opened.
- Loading never writes into the save's folder: listing and loading only read. A re-founded world is
  written when the player or the autosave saves, the usual way (the autosave goes to its own
  `<name> (autosave)` slot).

## 4. Packages

Three packages, run in order (each consumes the previous one's interface); none writes another's files.
The save-list mark's final look is a later tweak once Wrysk answers.

**READ-APART** (Opus high: the colony's one-owner and reference rules are dense).
Owns `crates/cubarium-voxel-fauna/src/snapshot.rs` (and the `pub use` line in
`crates/cubarium-voxel-fauna/src/lib.rs:390`), `crates/cubarium-voxel-colony/src/codec.rs`.
```rust
// cubarium_voxel_fauna
/// The save extensions of a saved animal layer (compressed or not) whose envelope this build may
/// not read: the envelope skipped as one MessagePack value, unread. Empty when there is no trailer.
/// Err for a positional or unrecognisable file.
pub fn exts_apart(bytes: &[u8]) -> anyhow::Result<Vec<(String, Vec<u8>)>>;
// cubarium_voxel_colony::codec
pub struct Detached { /* the ColonyState, every old animal id released */ pub colonists: Vec<BodyRecord> }
impl Detached { pub fn buildings(&self) -> usize; pub fn stores(&self) -> usize; }
/// Read a colony save (head, decode, validate) and release every reference to an animal id:
/// colonists through `forget`, claims on animals, hunt and butcher designations. `tick` books it.
pub fn detach(bytes: &[u8], tick: u64) -> anyhow::Result<Detached>;
pub struct Attached { pub bound: u32, pub set_down: u32 }
/// Install the colony layer and its state; each colonist record onto its new body
/// (`(old id, Some(new id))`) with its carry, needs, practice, wariness and urge and an idle job;
/// a record with `None` has its carry set down loose at its saved place.
pub fn attach(fauna: &mut Fauna, detached: Detached, bodies: &[(u64, Option<u64>)]) -> anyhow::Result<Attached>;
```
Must not touch `decode_over`'s behaviour, `SCHEMA`, `COLONY_SCHEMA` or `ColonyCodec::load`. The
implementer lists every animal-id-bearing field of `ColonySave` (grep `u64` in its types) and says how
each is handled. Check: `cargo test -p cubarium-voxel-fauna snapshot` and
`cargo test -p cubarium-voxel-colony codec`, through `/build/cubarium-tools/cargo-slot.sh`.

**REFOUND** (Opus high: couples founding, arrival, colony and the landing).
Owns `crates/cubarium-voxel-sim/src/refound.rs` (new), `habitat.rs`, `arrival.rs`, `saved.rs`,
`lib.rs` (the module line and the `land_layers` extraction).
```rust
// cubarium_voxel_sim::refound
pub const NEAR_M: f64 = 4.0;
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] #[serde(default)]
pub struct AnimalSummary { pub format: u32, pub tick: u64, pub fauna_schema: u32,
    pub lineages: Vec<LineageLine>, pub colonists: Vec<ColonistLine> }
pub struct LineageLine { pub name: String, pub arrival: String, pub bodies: u32, pub eggs: u32,
    pub heads: u64, pub at: Vec<[f32; 3]> }          // same derives and serde(default)
pub struct ColonistLine { pub id: u64, pub at: [f32; 3], pub age_ticks: u64 }
impl AnimalSummary {
    pub fn of(fauna: &Fauna) -> AnimalSummary;
    pub fn from_counts(animals: &[(String, u32)]) -> AnimalSummary;   // meta.json's
    pub fn to_json(&self) -> Vec<u8>;
    pub fn from_json(bytes: &[u8]) -> Result<AnimalSummary, String>;
}
pub enum Source { Summary, MetaCounts, Nothing }
pub enum ColonyPart { None, Kept(cubarium_voxel_colony::codec::Detached), Lost(String) }
pub struct Refounding { pub summary: AnimalSummary, pub source: Source, pub colony: ColonyPart,
    pub found_schema: Option<u32>, pub saved_colonists: u32 }
impl Refounding {
    /// From the decompressed fauna bytes (head, `exts_apart`, `detach`) and what else the save has.
    pub fn read(fauna_bytes: &[u8], summary: Option<AnimalSummary>, meta_counts: Option<&[(String, u32)]>, tick: u64) -> Refounding;
}
pub struct Refounded { pub source: Source, pub found_schema: Option<u32>,
    pub lineages: Vec<(Founder, usize /*asked*/, usize /*placed*/, usize /*elsewhere*/)>,
    pub skipped: Vec<String>, pub colonists: Vec<(u64, Option<u64>)>, pub landed: u32,
    pub colony_lost: Option<String> }
pub fn refound(world: &World, flora: &mut Flora, fauna: &mut Fauna, plan: Refounding) -> Refounded;
// habitat
pub fn arrive_near(world: &World, flora: &mut Flora, fauna: &mut Fauna, founder: Founder,
    units: usize, near: &[[f64; 3]]) -> (usize /*placed*/, usize /*elsewhere*/);   // arrive = arrive_near(.., &[]).0
pub(crate) fn roster_groups(..) -> [(ArrivalState, usize); Founder::COUNT];        // shared with seed_pre_rolled_reserved
// lib
pub fn land_layers(world: &World, flora: &mut Flora, fauna: &mut Fauna, at: [f64; 3], n: Option<u32>,
    ages: ArrivalAge) -> Result<(Option<u64>, u32), String>;                       // Sim::land_with calls it
// saved
pub const SUMMARY_FILE: &str = "animals.json";
pub fn load_refounding(dir: &Path, policy: &[Founder], fresh: &FaunaConfig) -> Result<(Saved, Option<Refounded>), String>;
```
Colonists are placed by `edit::Edit::place_animal(Founder::Colonist, At::Point{..}, BodySpec { age:
Young, fullness: Some(1.0), stomach: Some(1.0), .. })`, the landing's spec. `saved::save` also writes
`animals.json`. Must not change what a fresh founding places (the `roster_groups` move is behaviour-
preserving; the existing founding and arrival tests stay green unchanged) or any schema. Check:
`cargo test -p cubarium-voxel-sim refound`, then `arrival` and `habitat` filters.

**LOAD-WIRING** (Opus medium).
Owns `crates/cubarium-session/src/store.rs`, `crates/cubarium-session/src/session.rs` (the load handler
and `prepare_loaded_edited` only), `crates/cubarium/examples/voxel_census.rs`,
`crates/cubarium/examples/hosted_capture/main.rs`, `game/main.gd` (one notice branch),
`game/ui/save_slots.gd` (the row's mark, today's look).
```rust
pub enum OnAnimals<'a> { Refuse, Refound(&'a FaunaConfig) }
pub fn summary_file(dir: &Path, tick: u64) -> PathBuf;                 // animals-N.json
pub fn load_save_metered(dir: &Path, meter: &LoadMeter, animals: OnAnimals) -> Result<LoadedSave, LoadError>;
pub struct LoadedSave { /* as today */ pub refounded: Option<Refounded> }
impl SaveMeta { pub fn refounds(&self) -> bool; }
pub struct SlotInfo { /* as today */ #[serde(default)] pub refound: bool }
```
`load_save` stays `Refuse`. `save_voxel_snapshot` writes `animals-N.json` with the layers (failure does
not stop the world write, like `meta.json`); `prune_voxel_snapshots` prunes it. `prepare_loaded_edited`
resolves the params before the load and passes `Refound(&p.fauna)`; it returns the note line with the
`Prepared` (a private change), and the handler sends `load_note`. The save row, until Wrysk answers, keeps
today's look: Load shown, and today's `Why` label in its existing style with "Made by an older version —
its animals will be re-founded." Check: `cargo test -p cubarium-session store` and `world_save`; the
parent runs the Godot save-list test headless.

**SAVE-MARK** (later, Opus low; needs Wrysk's look call). Only `game/ui/save_slots.gd`: the mark Wrysk
picks, after LOAD-WIRING has merged.

## 5. Tests to write (separate test-author pass)

- Read apart: a layer with colony state, its schema faked higher with `statecodec::retag(bytes,
  SCHEMA + 1)`, gives the same extension bytes as the original's trailer; no trailer gives none; a
  positional or garbage file is an error.
- Detach and attach: buildings, stores and their fill, loose items and non-animal designations equal
  before and after; each colonist's carry, practice and needs on its new body under a new id; no claim,
  designation, op or seat names an old id; a record without a body sets its carry down at its saved
  place; the result saves and reads back (the colony's own validation passes).
- Same schema unchanged: save, then load through the app path; the fauna's bytes equal a load through
  `load_save`; `refounded` is none; a corrupted or deleted `animals-N.json` changes nothing.
- A save from the new build loaded as if one schema higher (retag the fauna file and `meta.json`; never
  write today's number): world and plant bytes equal; each body-founded lineage gets its saved count
  where the world has room, packs whole arrival groups; most bodies within `NEAR_M` of a saved place;
  colonists back with their carries; buildings and stores kept; the note names lineages by player label
  (no code name of the Veilhound).
- Before the summary: `animals-N.json` removed, counts from `meta.json`; above zero arrived, zero opened
  as a new world opens it; with no `meta.json` either, nothing placed and the new-world roster.
- A lineage name this build lacks is skipped and named; the rest re-found.
- Arrived with zero bodies stays arrived and empty (an extinct Veilhound does not come back).
- Colony unreadable (its entry retagged past `COLONY_SCHEMA`, or damaged): the save loads, no colony
  state, a landing party with its store if the save had colonists and none if it had none, the note says
  the colony was lost.
- Land or plants unreadable: refused, the error naming that layer.
- Tools: `saved::load` and `store::load_save` refuse the faked-higher save naming the animal layer; the
  switch loads it.
- Loading writes nothing: the folder's files and bytes are the same before and after both kinds of load.
- Save list: fauna higher → loadable and `refound`, no problem; flora higher → not loadable, problem
  set; same → not `refound`.
- The summary reads with missing and unknown fields; re-founding one save twice gives the same layer.

## 6. Questions for Wrysk

1. **How the save list marks such a save** (look). Side by side: (a) today's warning line under the
   details, new words, Load shown; (b) a small tag beside the name, "new animals"; (c) the Load button
   reads "Load with new animals". Suggest (a): it ships first, since it is today's look with new words.
2. **Ask before loading, or load and say so.** Suggest: load and say so in the notice strip.
3. **Colonist numbers change.** Colonists are named by body id ("Colonist 419"); re-founded ones get new
   ids, so the numbers change. Suggest: accept it, and the note lists old → new. The other way is
   giving colonists a kept name first, which is its own piece of work.

## 7. Save size

The world, plant and animal files do not change. Each snapshot gains `animals-N.json`: about 20 bytes
per animal plus a few hundred bytes. World 6 kept's 278 bodies make about 6 KB per snapshot, five
snapshots about 30 KB; a world of several thousand bodies, under 100 KB per snapshot. Small beside the
compressed world file.
