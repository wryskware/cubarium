---
design_status: research
last_reviewed: 2026-10-20
---

# Animal ECS Phase C follow-up review

Reviewed main at **e1c53c73970dd04a39098d12cb1a68d98ff45fdd**, including the
requested three commit messages, the Phase C changes in `17c657a1..e1c53c73`,
and the earlier review at `astra-fauna-ecs-phase-c-review-2026-10-20.md`.
Locations below refer to that checkout. `fauna/`, `colony/`, and `sim/` mean
`crates/cubarium-voxel-{fauna,colony,sim}/`.

This is source-traced engineering evidence, not canon. No build, test,
simulation, capture, or commit was run. Existing tests were read, not rerun;
commit-message test results are not independent verification. Lore was
unavailable; graft and the referenced source supplied context. The unrelated
rendering changes in the comparison range are outside this animal-ECS review.

## Verdict

The installed-codec, between-tick edit paths and the current colony jobs answer
the original failures. **D1, D3 and R1 are closed. R2 is closed by choosing one
shared job driver, not by making arbitrary Colony-set systems equivalent. D2
and the carry note remain incomplete across delayed codec installation.**
I found no new thread-count or query-order defect in the implemented boundary.

## Findings

### F1 — P2: installing the codec during a bare-loaded lift loses membership and carry

**Locations:** `fauna/src/ext.rs:103–118,145–147`;
`fauna/src/edit.rs:883–894,924–928`; `colony/src/lib.rs:788–804`.

Concrete sequence, using public operations and a valid saved carrier C:

1. `let mut f = Fauna::load(&bytes)?;` leaves the colony payload pending.
2. `let held = f.lift_body(C)?;` succeeds. `lift_exts` visits installed codecs
   only, so `held.exts` is empty although C has saved colony components.
3. `cubarium_voxel_colony::install(&mut f)?;` while C is held validates the
   payload, finds C absent from `IdIndex`, and classifies it as gone. It drops
   C's record, including its load, then consumes the pending payload on success.
4. `f.restore(held)` returns C's animal and side state, but no colony components:
   there are no extension bytes to reenter. The same omission affects set-down
   and a subsequent `restore_copy` into a clone of this layer.

A load of 0.75 kg becomes neither carried nor loose. This is a temporary lift,
not the documented policy permitting a genuinely dead bare-tool colonist's
record to be discarded. Installing before step 2 preserves the same body and
load, so the result depends on codec-install order. `Sim::new` also installs
the codec (`sim/src/lib.rs:490–493`), making assembly of a bare-edited layer
another way to reach step 3. No malformed save or direct ECS mutation is needed.

**Recommendation:** make pending extensions participate in the lift lifecycle,
or refuse the lift before any mutation until their codecs are installed. A
loader must distinguish a held body from a permanently departed one. Add a
small load → lift → install → restore test with distinct host/rider loads, and
cover set-down and restore-copy. The existing lifecycle tests install the codec
before lifting and therefore do not exercise this path.

### F2 — P2: the carry guarantee still excludes bare-tool departures

**Locations:** `fauna/src/ext.rs:78–83,128–130`;
`colony/src/lib.rs:784–804`.

Save a carrier holding 0.75 kg, bare-load it with `Fauna::load`, remove it with
`remove_body`, save again, then install the colony codec on the reloaded layer.
No codec was installed at departure, so `leaving` transfers nothing. The opaque
payload retains the carrier record until installation, where the `gone` branch
discards its carry without adding an item or booking an export. Aging death in
the bare layer has the same result. Saves remain loadable, but item mass falls
from 0.75 kg to zero.

This is an **existing limitation exposed by the stronger carry requirement**,
not a new regression introduced by CARRY-KEEP. The earlier policy explicitly
allows dropping dead bare-tool colonist records. That policy solves loadability;
it does not conserve their stock. The existing test
`sim/tests/colony_c_tests.rs:315–328` exercises this lifecycle but asserts only
successful installation, not retained mass.

**Recommendation:** before claiming universal carry conservation, require the
codec for such departures or preserve enough departure information for it to
transfer the load later to a defined stock owner. Keep the valid missing-body
load behavior; do not restore the old unloadable-save failure. If bare-tool
stock loss remains an intentional exception, state that exception explicitly
when closing the carry note.

## Closure evidence and boundary checks

- **D1 closed:** reconciliation supplies sorted departed IDs after despawn
  (`fauna/src/ecs.rs:818–864`); the colony releases both owned claims and animal
  target claims (`colony/src/lib.rs:220–230,818–822`). Saving additionally filters
  claimants against emitted records (`752–762`). Normal death/removal/lift no
  longer produces the invalid claimant combination or its clone panic. Loading
  also removes claims on missing animal targets (`809–814`).
- **D2 closed for already-installed codecs, open through F1:** lift captures
  all side kinds after the explicit place-cache reset, plus host/rider extension
  records; reentry spawns bodies before restoring those components
  (`fauna/src/edit.rs:669–707,735–786,880–928`;
  `colony/src/lib.rs:853–874`). Claims deliberately stay released. A refused
  set-down returns the retained bundle before changing its pose (`712–730`).
  Restore-copy into the intended same-layer clone retains extension state;
  its documented lack of a controller is pre-existing, not a new ECS defect.
- **D3 closed:** new raw IDs advance the allocator with checked addition before
  writes; introductions book stores; reentry of an older ID leaves the allocator
  alone (`fauna/src/lib.rs:4593–4619`). The chosen gap convention counts skipped
  IDs in both `births` and `introduced`, preserving `births - introduced == born`;
  it does not imply that those skipped IDs were physically placed. The added
  tests include a natural birth after insertion and refusal of `u64::MAX` before
  changes (`fauna/src/insert_c5_tests.rs:59–132`).
- **R1 closed:** the colony query mutates Job/Carry, not Body; `ext_view` gathers
  first and `ext_lane` writes through the existing lane. Finish gathers again
  before act (`fauna/src/ecs.rs:646–731`; `fauna/src/step/mod.rs:328–331`). Seats
  sort by animal ID; outputs apply in sequence, failed claims terminate the
  loser's outputs, and pickup moves one complete load
  (`colony/src/lib.rs:314–387,472–479`). Eligibility excludes unlisted, set-aside,
  and pending bodies. I found no conflicting system parameter or stale-action
  overwrite in this bridge.
- **R2 closed within the new contract:** live/static/frozen drivers and both
  overlap paths call the same boundary between read and finish
  (`sim/src/lib.rs:1094–1122,1181–1199,1292–1338`). The original separately
  registered `TickPhase::Colony` counterexample remains possible, but is now
  expressly unsupported (`350–364`); all job stages must enter the shared
  boundary. This is one of the alternatives recommended in the earlier review.
- **Carry closed for installed codecs:** `leaving` runs in rising animal-ID
  order before deletion, and appends loads under successive record IDs at the
  components' poses (`fauna/src/ecs.rs:789–800`;
  `colony/src/lib.rs:828–850`). No shared floating-point reduction or query-order
  allocation determines the transfer. Claims are released afterward. Animal
  stores remain accounted by their existing departure ledger; colony loads are
  separate stock. F1/F2 prevent an unconditional closure.

## Lifting marker and alternate-removal audit

`Lifting` is scoped correctly for normal execution: the wrapper marks the host
and its current riders, closes its own lane and structural sync, removes the
resource, **then** propagates `Err` (`fauna/src/edit.rs:883–894`). Missing-ID and
anchored-body refusals happen before removing any body (`669–674`), and the
extension lift hook is read-only. Neither success nor an ordinary error leaves
the marker behind. Restore/set-down/restore-copy do not set it.

There is no current nested-lift caller: the internal `Cx::lift_body` is called
only by that owner wrapper; lanes receive `Cx`, not the owning `Fauna`. A
successful lift synchronously removes the body before another tick can run, so
it cannot also age or die while held. A restored body can die next tick with no
stale marker. I did not invent a nested-lane failure from an inaccessible call
sequence. Unwinding panics do bypass marker removal, but the lane itself is not
transactionally unwind-safe; I found no supported error-recovery path that makes
this a separate actionable defect. Any future recoverable panic contract needs
safe scope cleanup for the whole lane, not only this resource.

The indexed Rust sweep found body despawns only in `reconcile_inner`'s two loops
(`fauna/src/ecs.rs:821,840`). Ordinary command removal, editor removal, and
terrain removal unlist bodies and reach that sync; they do not bypass its hooks
(`fauna/src/lib.rs:7679–7705`; `fauna/src/edit.rs:613–624`;
`fauna/src/step/begin.rs:131–149`). F2 is a codec-not-installed gap even though
the despawn itself reaches the correct function. Arbitrary external despawn
through `ecs_mut` is not an implemented departure path and was not used to
manufacture another finding.

The read tests cover installed-codec claims, riders, all retained side kinds,
restore-copy, allocator advancement, body-write timing, claim competition and
query permutations. They support the closures above but do not cover F1/F2's
stock guarantees. The next useful verification is those small lifecycle cases;
no long study or unsafe code is needed.
