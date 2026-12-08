# PARKED (Wrysk, 2026-12-03): smooth-mode flicker, until Wrysk raises graphics performance or asks

Pinned by Wrysk on 2026-12-03: do not start until they raise graphics performance again or ask for it.
Moved here from the sim-3x ledger on 2026-12-08 (WORKING_POLICY.md "Working ledgers").

What flickers in the smooth (temporal) mode:
- animal outlines;
- ledge edges;
- terrace edges crawling as the camera pulls back.

The map of where it shows: `art/gen/runs/sunmap-stale-2026-12-02/smooth-mode-flicker-map.png` (workshop
material, untracked).

Since then the captures moved off the temporal resolve (`light.antialiasing = four_samples`, 2026-12-07), and
Wrysk noted a default-AA rerun with FXAA/SMAA/FSR for later; that rerun is the natural moment to look again.
