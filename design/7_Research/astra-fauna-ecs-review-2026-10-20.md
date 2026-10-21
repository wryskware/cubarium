---
design_status: exploration
---

# Astra: fauna ECS review, 2026-10-20

Scope: `c041ffd3^..394e089e`, Phases A/B and the colony slot. All source
locations below refer to **394e089e**. Paths abbreviated `fauna/`, `sim/`,
and `colony/` mean `crates/cubarium-voxel-{fauna,sim,colony}/src/`.
This is independent engineering input, not a gate or an accepted design decision.

## Verdict

The ECS ownership, sorted emission, and end-of-tick reconciliation are a sound foundation.
I found no thread-count-dependent result in the inspected passes; the selected 41 tests pass.
Two defects remain: corrupt colony state escapes fallible loading, and strikes can read mixed-age flush state.
The accepted ordering changes are mostly explicit, but passing determinism tests does not establish ecological equivalence.
Phase C is sound as a destination; replacing slots with direct component writes and deleting roster mode need additional semantic work.

## Findings, ranked

### D1 — Defect: a corrupt colony payload turns a successful load into a constructor panic

**Locations:** `sim/saved.rs:55`, `sim/lib.rs:482`,
`fauna/snapshot.rs:294`, `colony/lib.rs:326`.

**Failure:** Start with a valid world, flora, fauna envelope, and extension trailer,
but put a truncated colony payload, an unsupported colony schema, or a nonexistent
body id inside that trailer. `saved::decode` returns `Ok`: fauna decoding retains
the opaque payload and controller restoration never installs its codec.
`Sim::new` subsequently installs it and panics on the codec's error.
Thus the normal fallible save-loading boundary reports success before discovering
that the saved simulation cannot be constructed. This is the known panic in the
brief, confirmed by its complete call path, not a newly discovered parallel race.

**Fix/test:** Install and validate the known colony codec inside the fallible sim
load path, or provide a fallible constructor and use it for loaded layers.
Keep unknown extensions opaque. Test all three payload failures through the
public load-to-sim path; require a useful `Err`, not a panic. The codec already
resolves all body references before inserting components, which is worth preserving.

### D2 — Defect: post-motion strike geometry reads a pre-motion flush record

**Locations:** `fauna/step/act.rs:89`, `:160`, `:585`, `:1321`;
`fauna/flush.rs:183`, `:211`.

**Failure:** A lower-id hunter completes its lunge on the tick when a higher-id
flyer's existing flush reaches `go`. Its old flush has `heading: None`; the
motion pass starts the burst, sets a heading, and moves the flyer clear of the
jaw capsule. All new body poses are gathered before any serial tail, but the
flyer's changed flush entry remains a claim until that flyer's tail.
The earlier hunter correctly misses the new position, then `fled` reads the old
entry and fails to increment `flush_escapes_by_founder`. Putting the flyer before
the hunter in id order makes the current flush record visible.
Conversely, a cleared/expired flush can remain visible to an earlier hunter.

This is a readout defect caused by a mixed snapshot, not evidence of nondeterministic
execution or incorrect contact geometry. It matters when evaluating the accepted
change that strikes now see prey after motion.

**Fix/test:** Publish every mover's flush outcome needed by strike resolution
before resolving tails, or pass that staged outcome to the strike explicitly.
Preserve the intended order of unrelated claims and ledger folds.
Test burst-start and flush-clear ticks with both relative id orders and 1/N threads.

### R1 — Risk: familiar public save entry points silently omit colony state

**Locations:** `fauna/snapshot.rs:256`, `fauna/lib.rs:4595`, `:4630`.

**Failure:** Give a body colony components and nonempty colony resources, then
save with `snapshot::encode(&fauna)`. It still compiles through `Deref<FaunaCore>`,
but writes only the core envelope. Load succeeds and later colony installation
creates an empty colony layer: membership, carried goods, and resources are lost.
A direct serde round trip of `Fauna` also serializes only the core.
`Fauna::save()` includes extensions correctly; the normal sim save path uses it.
This is an API compatibility trap, not evidence that the normal save path loses data.

**Fix/test:** Make the owner-facing snapshot encoder extension-aware and name or
restrict the core-only encoder explicitly. Decide whether direct owner serde is
intentionally core-only, and prevent its accidental use as a full-state save.
Test extension preservation through every supported public round-trip API,
including a load whose extension is still pending and an owner clone.

### R2 — Risk: colony decoding validates framing and body existence, not state invariants

**Locations:** `colony/lib.rs:100`, `:115`, `:129`, `:152`, `:331`;
`fauna/ext.rs:86`.

**Failure:** A syntactically valid payload can contain two records for one body
with different `Carry` values; both resolve, and the last insertion silently wins.
It can also load negative/nonfinite mass, out-of-range `Needs`, unsorted or duplicate
item ids, or `ColonyIds.next` below an existing id. These contradict the represented
types' documented invariants but are installed unchanged. Duplicate extension
names similarly collapse by last value when collected into `pending`.
The current no-op jobs do not consume these values, so downstream stock arithmetic
or id-allocation failures are a future risk, not an observed failure of today's pass.

**Fix/test:** Validate a decoded colony value before mutating the ECS: uniqueness,
ordering, finite bounded quantities, rising ids, and references within the colony
data. Reject duplicate extension names. Add small malformed-payload fixtures and
assert both an error and no partially installed colony records.
This complements D1: propagating codec errors cannot catch invalid states the
codec currently accepts.

### R3 — Risk: nursing's disjoint-transfer assumption fails for overlapping generations

**Locations:** `fauna/nurse.rs:185`, `:247`, `:275`, `:304`.

**Failure:** Configure a weaning age long enough that mother M is still dependent
on grandmother G after M has child C. Use ascending ids G, M, C, all within nursing
range, G above her reserve floor, M exactly at her floor, and C with reserve room.
The former mother-by-mother serial transfer credited G→M before calculating M→C.
The new pass calculates every mother's donation before crediting any young:
M gives zero, then receives G's donation. C misses this tick's provisioning.
`dependent_body` tests age and a mother link; it does not exclude bodies with young.
The comment that another mother's transfer cannot reach a mother's young does not
establish independence when a receiver is itself a giver.

**Fix/test:** Add this three-generation case. Either preserve serial mother order
for such dependency chains, or explicitly accept and document the one-tick
generational lag. Do not impose a new weaning/maturity constraint merely to make
the optimization valid. This is conditional on configuration/state; I have not
shown that default populations reach it.

### R4 — Risk in Phase C: replacing staged side slots with `Mut` breaks bail rollback

**Locations:** `design/fauna-ecs-plan-2026-10-19.md:397`;
`fauna/step/controllers.rs:254`, `:379`, `:648`;
`fauna/own.rs:348`, `:390`.

**Failure under the proposed migration:** A due, ground-moving Seedporter has
refused-motor feedback, so its decision increments `pressed`. In daylight, with
the catch branch eligible, that decision then calls `with_live` and bails.
Today `into_writes` discards the staged side edits and the caller restores the
body; the serial retry increments `pressed` once.
If `pressed` becomes a directly mutated component while the existing rollback
still restores only `Body`, the retry increments it again. Replan timing changes
even with one thread. Deletions and newly present optional records have the same
rollback problem.

**Fix/test:** Keep transactional side writes, or restore every touched side
component, including its prior absence, before retry. Add this forced-bail test
before S7a, plus a delete/insert case and a cold glider-cache bail.
This is not a defect in the landed copy-on-write implementation.

## What holds up

- `Bodies` makes authority explicit. `to_frozen` gathers component changes;
  `to_roster` and `to_components` transfer authority deliberately
  (`fauna/ecs.rs:144`, `:153`, `:166`). I found no lost body write in the inspected
  maintenance, controller, act, birth, or death paths.
- Emissions are sorted by `(animal id, per-body sequence)` before applying.
  The relevant float sums and contention applies use stable body/partner order;
  I found no HashMap traversal leaking an unordered fold into these results.
  Riders sort by host/rider and then receiver; nursing's normal disjoint broods
  have stable arithmetic. R3 concerns dependency semantics, not thread count.
- `IdIndex` joins use ids rather than assuming dense indices. Terrain removal
  unlists an existing entity; pending births remain at the roster tail until
  reconciliation. A gap or removed maximum id does not make a newborn an old
  body. The boundary preserves monotone ids (`fauna/ecs.rs:138`, `:203`, `:610`, `:661`).
- Controller application writes all own records before any cross-body claims
  (`fauna/own.rs:699`). Circadian bails leave their original body available and
  mirror the serial retry back into components (`fauna/step/maintenance.rs:548`,
  `:577`). The face-sky cache is terrain-derived rather than body-order-derived.
- The dry teacher wraps its copied core in an owner, runs through `with_parts`,
  then settles before extracting it (`fauna/dry.rs:275`, `fauna/ecs.rs:747`).
  Normal mutation through `with_layers_mut` reaches the owner sync protocol.
  Owner clone preserves extensions; this is distinct from R1's core-only encoders.
- Birth eligibility and its query share the updated own body; `depart` still
  releases gestation escrow before weighing corpses, removes the dying group,
  deposits corpses, then frees surviving riders (`fauna/step/births.rs:853`,
  `fauna/step/deaths.rs:313`). These merit narrow ordering tests, not a rewrite.

## Accepted ordering changes and evidence limits

Newborns deliberately skip this tick's death check and burr pickup. That grants
a one-tick grace period even to a newborn in an immediately lethal location.
Strikes seeing post-motion prey can change hits and survival; D2 is an unintended
inconsistency within that accepted ordering. Nursing/voiding before dispersal
and drop-off can change who receives a transfer or where waste lands that tick.
I found no extra lost-write explanation for those changes.

The earlier first-sampling feedback reset is coherent with controller observation
and the dry-teacher copy. The four field updates do not acquire a dependency on
each other's freshly written outputs in the inspected implementation.
None of this establishes unchanged long-run ecology; no census was run here.

One targeted nextest run passed **41/41** selected ECS/barrier/colony tests,
with 1,749 skipped:
`timeout 270 cargo nextest run -p cubarium-voxel-fauna -p cubarium-voxel-sim -E 'test(ecs_) | binary(colony_slot) | binary(ecs_barrier) | binary(ecs_life) | binary(ecs_home) | binary(ecs_motion)'`.
The three reviewed crate trees matched the baseline at test time.
Findings above are source-traced; I did not add reproduction tests.

Useful remaining tests, beyond those attached to findings:

- Multiple departures sharing a site, including gestation escrow and a host with
  a surviving rider: assert corpse/deposit ordering and conservation.
- Two eaters on one finite stock and two groomers targeting one rider:
  assert the lower-id serial winner and exact remaining stock.
- Newborn burr exclusion on its birth tick, followed by inclusion next tick.
- `turned_back_own` and glider bail paths with nontrivial preexisting side state.
- Dry-teacher copy at 1/N threads with due/non-due brains and saved memory.
  Existing `dry_tests.rs:72` and `:111` already test noninterference and teacher
  agreement; the gap is targeted ECS/mode coverage, not an absence of dry tests.

## Phase C

Proceed with the component destination and schema 95, but expand its engineering
contract before treating S7a/S7b/S8 as mechanical data moves:

1. **S7a:** Preserve R4's transaction boundary. Also preserve frozen cross-body
   side reads: `Own::percept` reads another body's old record (`fauna/own.rs:480`).
   Moving that map into mutable queried components needs a frozen projection,
   not access to another worker's live value. Retain all-own-writes-before-claims
   ordering. Optional records need an explicit representation: for example,
   always-present `Option<T>` wrappers avoid structural changes inside a pass.
2. **S7b/save:** Build one id-sorted record table with explicit saved/session-only
   fields, absence semantics, and reference validation. Schema 95 must cover the
   whole migration, clone, and coexistence with the colony trailer.
   Death cleanup also includes references *to* a dead id in surviving state;
   despawning its own components cannot replace that cleanup.
3. **S8:** “Every stage is in component mode by then” is not true just because
   the maps have moved. Live bails, pack/dispersal applies, feeding, hits, grooming,
   births, and `depart` still mutate the roster. Port those serial applies to an
   explicit component-access context first; then delete roster authority.
   Keep pending-spawn visibility, anchor exclusion, and the single structural
   barrier explicit while splitting `FaunaCore`.
4. **Colony jobs:** Today's query only counts entities and intentionally includes
   a terrain-removed colonist until settlement (`colony/lib.rs:174`, `:186`).
   That is harmless for the current diagnostic, not a safe job eligibility rule.
   Before jobs write held actions, exclude unlisted bodies, synchronize body
   authority at the slot, and apply in animal-id order. Otherwise a removed
   colonist can consume stock, or a component action can be overwritten by a
   roster-ahead scatter. Test that exact mid-tick removal/write boundary.

The strongest next investment is these small adversarial fixtures and explicit
apply interfaces. More broad 1/N equality tests alone will miss deterministic
stale reads, changed tie rules, and rollback mistakes.
