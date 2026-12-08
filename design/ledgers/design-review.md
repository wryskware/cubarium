# Design review (thread cubarium-b2, started 2026-12-08)
Wrysk 12-08: a Fable thread for judgement on in-flight work ("does this make sense", "can it be done
differently"), not code review and not orchestration. It builds nothing. Later it turns into planning and
writes handoff documents for new orchestrator threads.

## Decided here 12-08, not shipped (owner: demo-loop thread cubarium-92, told; it is their CISTERN-3)
- Camp water: drinking ~3 L a colonist a game day plus cooking at the grill taking water; only the drinking
  share is lethal. Cistern: sunk, lined, stone kerb, plank lid with an open draw hatch. Words: direction.md
  Colony, 12-08.

## Open with Wrysk (one at a time)
- ASKED 12-08, no answer yet: run the scenario once unprepared (three colonists, 512 map, with animals,
  through the first dry season; `voxel_census` with a `colony=` spec) BEFORE more preparation design (A),
  or keep the agreed build order and play at the end (B). My suggestion: A.
- Not yet discussed, in this order:
  - Only colonists get thirsty; animals do not drink. Shrinking water holes as the dry season's picture.
  - Wrysk's attention is the bottleneck: ten threads, queues of calls, saves breaking (fauna 102->104).
  - Worn pieces is full-game work in a three-colonist demo; the marketing risk is faces at voxel scale.

## Facts
- First dry season on the 512 map: table falls ~1-2 cm, lake area unchanged (810 m2). A colonist can
  always walk to the lake, so thirst never bites; small streams and ponds were not tracked.
- Parked: soil seepage, ground layers, wells -> design/wells-ground-plan-2026-12-08.md (design/parked.md).
