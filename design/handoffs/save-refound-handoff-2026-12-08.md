---
design_status: proposal
last_reviewed: 2026-12-08
decision_refs: []
---

# Handoff: a save whose animals cannot be read loads anyway, with the animals re-founded

Written by the design-review thread for a new builder thread, on Wrysk's go (2026-12-08). It is a plan,
not a spec: where it is silent, do the plain thing and say what you chose.

## What this is, plainly

A saved world is the land, the water, the plants, the colony and the animals. When a new build can no
longer read the saved animals, the game today refuses the whole save. Instead it loads everything it can
read and puts fresh animals into the world: the same kinds, in about the same numbers and places, and the
colonists by name. An ordinary game would do the same: keep the world and re-create the creatures.

## Why

- Wrysk cannot play their saved world to test anything. The animals' save layer changed format six times
  in six days (fauna schema 99 to 104, `crates/cubarium-voxel-fauna/src/snapshot.rs`, the history comment
  above `SCHEMA`). "World 6 kept" is at fauna 103 and main refuses it.
- Those six were changes of meaning (packs became bonds, bellwings stopped breeding as insects, units
  changed), not added fields. Added fields already load without a bump (schema 98, state by field name).
  So Wrysk's call stands: no migration code, no dual-version loaders. This work adds none.
- The world layer (schema 30) and the plants (49) change far less often. Refusing them with the animals
  is the part that costs Wrysk their world.

## Decided (Wrysk, 2026-12-08, in the design-review thread)

- No conversion of old animal state. Old bodies are not read.
- On an animals mismatch the game re-founds the animals and loads the rest.
- What is lost is accepted: bonds, family lines, memories, pregnancies, gut contents, ages. A re-founded
  world is for playing and testing, not for measuring the ecology.

## The design

1. **A roster summary in every save**, in a plain named form that never needs a format bump (missing
   fields take a default, unknown ones are ignored): for each lineage, how many and where (positions may
   be coarse); for each colonist, the name, place, age, body and look, and anything else the player would
   notice missing. `meta.json` already carries the count per lineage and each layer's schema number, so
   saves written before this work re-found from those counts with ordinary founding placement.
2. **Re-founding uses the path a new world uses** to place a lineage (founding and arrival). It must not
   be a second way to make an animal: the point is that every feature already keeps founding working, so
   this code needs no change when the format moves again. Lineages come in as arrived, not pending
   (arrival by capacity, schema 100). A lineage the summary names that this build no longer has is skipped
   with a note.
3. **The colony survives.** Buildings, stores and their fill, items and designations are saved today as
   a save extension inside the animals' file (`crates/cubarium-voxel-colony/src/codec.rs`, installed by
   `install_save_ext`), so they are lost with the animals. Make them readable when the animals are not:
   their own file in the save, or the extension trailer read apart from the animals' state; your call.
   Colonists get new bodies, so whatever ties a colonist to the colony binds again by a stable name or
   id from the summary. Jobs in flight may be dropped; what a colonist carried should not vanish.
4. **The colony's own format can still change.** When it cannot be read either, the game loads the land,
   water and plants, re-founds the animals and the three colonists, and says the colony was lost. Do not
   refuse the save for it.
5. **Land, water or plants that cannot be read still refuse the save**, with a message naming the layer.
   Re-growing plants from a summary is not part of this work.
6. **The books.** Use the founding path's own booking for the new bodies. Do not try to conserve mass
   across the re-founding; say in the load note that totals moved.
7. **The player is told.** The save list can know before loading (`meta.json` has the schema numbers):
   show that this save's animals will be re-founded instead of showing it as unloadable. After loading,
   one line says what was re-founded and what was lost. Loading never changes the save's files; a
   re-founded world is written only when the player or the autosave saves, in the usual way.
8. **Tools do not do this silently.** Headless runs and measurements (`voxel_census`, captures) keep
   refusing by default, so no ecology result comes from re-founded animals by accident; give them an
   explicit switch. `load_without_fauna` in `crates/cubarium/examples/hosted_capture/main.rs` is the
   existing precedent for loading a save without its animals.

## Where to start reading

- `crates/cubarium-voxel-sim/src/saved.rs`: `decode`, `load`, `save`, `restore`, `install_colony`.
- `crates/cubarium-voxel-fauna/src/snapshot.rs`: the envelope, `SCHEMA`, the extension trailer
  (`crate::ext`); `cubarium_voxel::statecodec::head` reads the schema without the rest.
- `crates/cubarium-voxel-fauna/src/arrival.rs` and the founding code it calls.
- The app's save list and load path (Godot side and `crates/cubarium-session`), and where `meta.json` is
  written.
- WORKING_POLICY.md "Ecology and simulation code" (what bumps a schema), AGENTS.md hard limits 2 and 5.

## Left to you

The summary's file and fields; where the colony's state lives; how positions are stored and how a
position that is no longer valid is handled; the wording of the notes; the package split. Route and brief
by the global rules; tests come from a separate `test-author` pass that works from this document.

## Done means

- A copy of Wrysk's "World 6 kept" (fauna 103; counts in its `meta.json`) loads on main in the game with
  its land, water and plants, and animals re-founded at about its counts. Never load the original: copy
  it first, and never write into `~/.local/share/godot/app_userdata/Cubarium/saves/`.
- A save written by the new build, then loaded by a build whose animals' schema is one higher, comes back
  with its buildings, stores, colonists by name and animals near their old places. A test can fake the
  higher schema; it must not pin today's number.
- A same-schema save loads exactly as before: no re-founding, nothing changed in the bytes it reads.
- Wrysk has played a re-founded "World 6 kept" and said it is usable.

## For Wrysk (file each with `/home/wrysk/wryskware/corgi-inbox/corgi-inbox ask` when the work reaches it)

- How the save list marks a save whose animals will be re-founded (a look call: show the options side by
  side).
- Whether loading such a save should first ask, or just load and say so. Suggested: just load and say so.
- A line for WORKING_POLICY.md once it works ("a fauna schema bump no longer costs Wrysk a world; say in
  the commit that animals are re-founded"). Rule files change only on Wrysk's go.
