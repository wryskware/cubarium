---
design_status: exploration
last_reviewed: 2026-10-20
---

# Astra: animal ECS Phase C review

Reviewed **d81abcbcd588** (`d81abcbc`), with changes scoped to
`7fd7fb16..d81abcbc`. All source locations below refer to that commit, read
through Git rather than the moving checkout. `fauna/`, `colony/`, and `sim/`
abbreviate `crates/cubarium-voxel-{fauna,colony,sim}/`; paths include `src/`
or `tests/` explicitly.

This is independent engineering **input, not a gate**. The ECS plan and colony
roadmap supply intent, not additional accepted design decisions.

## Verdict

Phase C substantially answers the earlier authority warning: serial body writes
now have an explicit component-access context, side writes have a defined close,
and frozen readers cannot accidentally reach a mutable roster through the core.
I found no thread-count or query-order defect in the existing fauna passes I
traced. Three defects remain at lifecycle/API boundaries: colony claims can make
a post-departure save unloadable and cloning panic; lifting loses persistent
per-body state; and raw insertion can invalidate the ID allocator. Two additional
integration risks need handling when the colony slot starts writing bodies or
gains independently scheduled jobs.

These findings are source-traced, not executable reproductions. I ran no builds,
tests, simulations, or captures, and changed only this report. Existing tests
were inspected at the pinned commit; C-TESTS-4 and subsequent main changes are
outside this review. Reported byte equality is useful evidence for exercised
ticks, but does not cover the boundary scenarios below.

## Findings, ranked

### D1 — A departed claimant leaves an unloadable colony save and a panicking clone

**Locations:** `colony/src/lib.rs:316–325,410–418,432–459,464–485`;
`fauna/src/ecs.rs:720–762`; `fauna/src/ext.rs:96–106`;
`fauna/src/edit.rs:602–613`.

**Failure scenario:** Make existing body C a colonist, and give it a valid claim,
for example `Claims[Target::Site([1, 1, 1])] = C`. The state passes the colony
validator while C stands. Let C die, or call `remove_body(C)`. Reconciliation
despawns its entity, including its colony components, but does not remove its
claim from the colony resource.

The next colony save contains the claim and no `BodyRecord` for C.
`ColonySaveIn::validate` rejects it because the claimant is not a colonist.
`saved::decode_fauna` therefore returns an error for a save produced from valid
state by an ordinary departure. `Fauna::clone` is worse: it round-trips installed
extensions and panics when this codec rejects its own bytes.

The load-time `gone` filter does not repair this case. It runs **after**
validation and finds missing bodies only among records present in the payload.
That handles a stale, opaque extension retained by a bare tool; an installed
codec has already omitted the dead body's record.

Today's no-op colony pass does not create claims itself. This is a defect in the
implemented nonempty resource/save lifecycle, exercised by a valid populated
slot; it is not a claim that an untouched placeholder colony spontaneously
creates the bad state.

**Why tests miss it:** `sim/tests/colony_c_tests.rs:219–240` kills a colonist with
carry and needs, but no claim. Its bare-tool death case at `311–324` retains the
old payload, the different case the load-time filter supports. Malformed-input
validation tests verify rejection, not that valid runtime transitions continue
to produce loadable saves.

**Smallest fix:** Remove claims owned by departed colonists before save/clone
can observe the transition, covering both the tick barrier and between-tick
removal. The codec should also avoid emitting claims absent from its emitted
body records, so it cannot serialize this invalid combination. Prune dead animal
targets separately when they represent live reservations; removing a dead
owner's components cannot clean references held in another resource.

### D2 — Lift/restore now destroys saved side state and colony membership

**Locations:** `fauna/src/edit.rs:141–152,658–699,727–773,865–903`;
`fauna/src/ecs.rs:720–762,855–871`; `fauna/src/side.rs:555–565`;
`colony/src/lib.rs:45–85`.

**Failure scenario:** Give a body nonempty saved `tree_checks`, `rest_asks`,
`brain_bouts`, `heard`, or tactical memory, then call `lift_body(id)` followed
immediately by `restore(lifted)`, without advancing time. The lift carries the
animal, riders, controllers, percepts and place memory only. Closing that edit
despawns the lifted entities and forgets **all** their projected side entries.
Reentry restores only the captured subset. The same animal ID comes back with
the other saved records absent.

This is a Phase C regression for an immediate lift/cancel: at `7fd7fb16` those
other maps remained on the core across this operation. They now disappear with
the component. For example, a Seedporter loses its remembered tree checks, and
a granted brain rest bout loses its stored end tick. These are among the eight
saved kinds, not just deliberately invalidated route caches.

A placeholder colonist is also eligible for this edit. Its `Colonist`, `Job`,
`Carry`, and `Needs` components are not captured at all, so it returns as an
ordinary animal, with any load gone. `restore_copy`, intended to save a lifted
body at its original location, has the same omission. Claims can additionally
trigger D1 while that body is held.

**Why tests miss it:** The side tests deliberately verify that despawn removes
every kind (`fauna/src/side_s7a_tests.rs:263–305`;
`side_s7b_tests.rs:329–378`). Their save/load tests keep bodies resident.
Those are correct checks for death, but do not distinguish temporary removal
from death. The inspected lane tests do not perform a lift/restore round trip
with nondefault saved side kinds or extension components.

**Smallest fix:** Give lifting an explicit retained-state bundle: preserve all
saved side kinds for the body and its riders, while resetting only the session
kinds the edit intends to invalidate. Restore that bundle before the recreated
entity becomes observable. For colony components, either retain extension-owned
per-body state through a lifecycle hook or explicitly refuse lifting colonists
until that path exists; silently stripping membership is not a safe fallback.
Keep the current IDs rather than allocating replacements.

### D3 — The new raw insertion API can collide with the next allocated animal ID

**Locations:** `fauna/src/lib.rs:4580–4589,7965–7966,8045`;
`fauna/src/ecs.rs:223–240`; `fauna/src/live.rs:214–225`;
`fauna/src/snapshot.rs:592–598`.

**Failure scenario:** In a layer whose next ID (`ledger.births`) is N, copy a
valid animal, assign the copy ID N, and pass it to the public `insert_body`.
The advertised raw-add branch inserts it through `reenter`, but never advances
the allocator. An immediate save is rejected on reload because its maximum ID
is not below `ledger.births`. The next normal introduction/birth allocates N
again; insertion then fails the lane's strict increasing-ID assertion.

`reenter` is appropriate for a lifted body from this same layer: its old ID was
already allocated and the counter remained ahead. Sharing that implementation
with arbitrary raw additions does not establish the same invariant. I found no
collision in the ordinary same-layer lift/return path itself.

**Why tests miss it:** The raw insertion callers at this commit are nest-query
fixtures (`fauna/src/nest_index_tests.rs:42–64`;
`nest_index_off_tests.rs:18–24`). They add IDs to arrange geometry and query
crowding, without following the additions with a normal allocation or validated
save/load.

**Smallest fix:** Separate trusted reentry from new-body placement. If raw
insertion is only a fixture tool, restrict it accordingly and document its
invariants. If it remains a supported tool API, enforce the allocator invariant
on fresh additions, handle overflow, and define their accounting. Preserve the
old-ID reentry path for lifted bodies; do not blindly reinterpret reentry as a
new birth.

### R1 — Colony body writes need a shared access and synchronization contract

**Locations:** `colony/src/lib.rs:184–200`;
`sim/src/lib.rs:1172–1185`;
`fauna/src/ecs.rs:119–129,179–198,272–279,595–599,838–842`;
`fauna/src/step/mod.rs:310–313,328–331`;
`fauna/src/step/act.rs:82–91`.

**Failure scenario for the next slice:** Extending the current `ColonyParam`
query with `&mut Body` puts overlapping mutable body queries in
`sys_read_copy`: it already takes `FaunaParam`, whose `Bodies` query writes all
bodies, alongside `ColonyParam`. Sequential calls inside `serial_bio` do not
make those simultaneously declared system parameters disjoint; initialization
will reject the conflict.

Moving the write to a separate system avoids that conflict but exposes another
part of the same missing contract. After the controller stage the roster is
`Fresh`. A direct ECS body write does not change `RosterSync`. Consequently
`finish`'s `to_frozen` can do nothing, and the motion pass constructs
`Own::frozen` from the old row and writes it back over the component. A job's
new held action can be silently lost in the same tick.

The current colony query also has no `Listed` check: it intentionally counts
entities removed earlier in the tick until the barrier. A real job must not
consume stock or make a reservation for such a body, or for an anchored body
temporarily excluded from the fauna phases.

**Why tests miss it:** The installed colony pass only counts its colony
components. No tested job writes a body between reads and finish, and the
current query contains no overlapping body access. End-of-tick agreement can
still pass after an external write was overwritten.

**Smallest fix:** Introduce a narrow colony-to-fauna write bridge used by both
drivers. Borrow conflicting parameters sequentially (for example with
`ParamSet`), enforce eligibility through the listed state, and mark/gather body
changes before the act. Reuse the fauna rule of per-body outputs followed by
an ID/sequence-ordered apply for shared reservations and stock transfers.
For roughly 100 colonists, batch those outputs into one apply rather than
opening a whole-fauna lane per job. No capacity shortfall is established here;
the immediate risk is incorrect ownership and publication.

### R2 — Adding a system to `TickPhase::Colony` has different timing at one thread

**Locations:** `sim/src/lib.rs:561–587,1083–1091,1127–1185`;
`colony/src/lib.rs:193–205`.

**Failure scenario for parallel jobs:** Add a job system to the advertised
`TickPhase::Colony`, with its body synchronization handled as in R1. In the
copied overlapped schedule, that system runs after animal reads and before
animal finish. In the one-thread overlap path, `sys_read_copy` runs the entire
`serial_bio`, including the inline colony call **and animal finish**, inside
`TickPhase::Begin`. The separately added colony system then runs after the act.
Its action affects a different tick, or is replaced by the next controller
decision. A colony read system likewise observes different-age bodies.

The existing no-op pass is explicitly called inline at the right point, so this
is an extension risk, not a present thread-count discrepancy in its counter.
Every additional independently scheduled job would need equivalent treatment.

**Why tests miss it:** The schedule test
`sim/tests/colony_c_tests.rs:165–185` checks that the built-in pass runs exactly
once and counts a standing colonist. It installs no additional colony-phase
system that observes or changes the act's inputs.

**Smallest fix:** Make the actual colony scheduling boundary equivalent across
the drivers before registering independent job systems. Either split the serial
bio path around that boundary while retaining its pre-water reads, or have one
shared colony driver explicitly execute all job stages there. Adding systems
only to the phase set is insufficient today.

## Earlier Phase C warnings: answered and remaining

- **Live body access is substantially answered.** `Comps::new` sorts by animal
  ID and excludes unlisted entities (`fauna/src/live.rs:155–170`); lanes include
  pending spawns, and set-aside bodies return to their existing components
  (`174–267`). Pack/dispersal applies, feeding, hits, grooming, births and
  departures now receive a `Cx`. Pending newborns remain outside entity passes,
  and the burr lane uses `pending_from`. I did not find a duplicate tick or a
  newborn leaking into the death pass in these paths.
- **The side-write and bail warning is answered for the current passes.**
  Lane overlays read their own writes, and close writes each touched
  `(kind, id)` to both its component and projection
  (`fauna/src/side.rs:143–162,249–270,466–482`). Unordered overlay application
  assigns distinct slots; it does not fold floats. Controller bail restores the
  body and every touched side kind, including prior absence, before live retry
  (`fauna/src/step/controllers.rs:248–295`). This addresses earlier R4.
- **The earlier mixed-age flush defect is answered.** All staged flush changes
  are published before the first serial tail
  (`fauna/src/step/act.rs:94–117`). The circadian frozen-row refresh remains an
  explicit special path, with the redone bodies copied back to components
  (`fauna/src/step/maintenance.rs:580–621`); it is not general roster authority.
- **Books/config isolation holds in the inspected per-body passes.**
  `Books` exposes no mutable dereference, and their closures receive a shared
  `See`/core. I found no interior-mutable ledger or config handle escaping that
  split. `config_mut` uses `Arc::make_mut`
  (`fauna/src/live.rs:715–765,873–879`). This does not automatically protect
  future colony resource writes; R1 describes that boundary.
- **The persistence migration covers the enumerated kinds.** All eight saved
  and 27 session kinds in the side table retain their old serde classification.
  Decode reconstructs saved side records, loads brain memory separately, and
  seeds lying-up session state (`fauna/src/snapshot.rs:319–359`). Earlier D1,
  R1 and R2 have concrete repairs in fallible sim decoding, the owner-facing
  extension-aware encoder, and colony validation. D1 above is a new runtime
  lifecycle interaction with that validator. Earlier nursing R3 is explicitly
  recorded as the accepted one-tick generational lag
  (`fauna/src/nurse.rs:244–254`), not silently claimed equivalent.

Component deletion cleans the departed body's own side state, not all incoming
references. Some references intentionally represent memory or ancestry and
should expire or resolve through existing readers rather than be erased
indiscriminately. Live reservations such as D1 require explicit cleanup.
Likewise, before carry becomes real harvested stock, departure must transfer it
to a defined stock owner: today's entity deletion drops `Carry`, and the colony
death test currently expects that disappearance. The roadmap's conservation
audit is future work, not something the present slot implements.

## Tests that would catch these

1. **D1: claim-owner departure.** Start from a colony state that successfully
   saves, loads and clones; give one colonist a site claim and another colonist
   an unrelated claim. Exercise aging death and between-tick removal separately.
   Require the departing owner's claim to disappear, the survivor's to remain,
   clone not to panic, and the resulting save to load. Also test a dead animal
   target claimed by a surviving colonist.
2. **D2: temporary removal.** Seed all eight saved side kinds with distinguishable
   values, plus intentionally resettable session state. Lift and immediately
   restore, then test set-down and save-via-`restore_copy`. Compare retained
   kinds and IDs, including riders. Repeat with nondefault colony components;
   require either complete retention or an explicit lift refusal.
3. **D3: raw insertion followed by allocation.** Add a valid raw body at the
   next allocator ID. Require validated save/load and a subsequent normal
   placement to succeed with unique rising IDs, or require the unsupported raw
   addition to be refused before state changes. Separately return a lifted
   lower-ID body after newer births and assert its original ID survives.
4. **R1: a real body-writing colony probe.** Through the intended job interface,
   replace one held action between reads and finish. Verify the current tick
   executes that action and initialization has no query conflict. Include a
   body unlisted by terrain and an anchored body; neither may perform the job.
   For a parallel apply, make two colonists compete for one finite stock and
   assert one deterministic winner and exact conservation.
5. **R2: a separately registered phase probe.** Put an additional system in
   `TickPhase::Colony`; record the pose it reads and the action it requests.
   Compare its position relative to the act on chained, static, frozen-water
   and overlapped schedules at one and multiple threads. Count-only checks
   are insufficient.

Keep these as small constructed scenarios. Compare query-order permutations as
well as thread counts; include session kinds when checking side state, since
equal save bytes cannot establish their equality.
