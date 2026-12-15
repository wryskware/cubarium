# Ecology tasks
Flora, fauna and the balance of the living world. Format and rules: design/tasks/README.md.

## Decided, not shipped
- Siphonreed rootstock, for the lake that falls in the dry season, in the first demo: a rootstock that survives
  dry mud and deep water, shoots that die back and come up where the water is right, runners that lay rootstock
  across the bed. Then two full dry-and-wet cycles on the game's settings, counting reeds, glassfilm, snails and
  umbrellafronds (which depend on the lowered water table). Wrysk 2026-12-08. Status: not built.
  Detail: design/flora.md "Siphonreed"; design/lake-drawdown-plan-2026-12-08.md.
- Stonecushion as an alien succulent folded into the rebalance "when its ready": succulent numbers, thin-soil
  gate, shore fix. Wrysk 2026-12-03. Status: built on an unmerged branch, still rare in runs; not on main.
  Detail: design/bird-art-and-eco-balance-plan-2026-12-08.md "Stonecushion"; design/flora.md "Ground cover looks".

## Planned
- Ecology rebalance from the food pyramid down, orchestrated by an agent thread, not by Wrysk picking dials.
  Wrysk 2026-12-03; 2026-12-08: now, in one pass with the rimling, the skewgaze and thirst (thirst shipped
  3ae4354e8, unbalanced). Status (12-10): its own topic, "Ecology rebalance topic routing", owns package F of
  design/thirst-plan-2026-12-08.md. Status (12-11): round 1 found four broken mechanisms, now fixed on main
  (grazers drink beside resting hunters; flyers read rain on the game clock; the skewgaze gleans and eats until
  full; the dry season dries the soil under desert air, the Core taking the excess), plus lean decomposer food
  and bloomcrown fruit falling in three days (Wrysk). Round 3, the new control on two seeds, is running; then
  decomposer roles if capgnawers stay above band, and the colonists' wild food. Plan
  /build/scratch/ECO-REBALANCE/plan/plan.md.
  Findings so far: design/handoffs/rimling-skewgaze-founding-2026-12-08.md. Detail: design/bird-art-and-eco-balance-plan-2026-12-08.md.
- Plants that stand apart, from one general rule: fewer plants, spaced wider, with open ground between; the
  spacing to emerge from light, water and room, not from a number for each species. Wrysk 2026-12-14. Status:
  on main: the light rule (0f68dff30: upkeep at the world's productivity, full crown shade, crown room) and root
  water really shared (94632cb21: income follows the water got, roots reach under the crown, the bigger drinks
  first; drink 2.2x and the plant step +25 % in time, the whole tick +1.6 %). Waits on: Wrysk playing it;
  root water's effect shows only through a dry season (the rebalance's next 40-day controls). Detail:
  design/handoffs/plant-spacing-2026-12-14.md; design/flora.md "How close plants stand".
- Glowcaps as troops on a hidden mycelium, out of the open fields (55,665 glowcap stands in Wrysk's save, and
  they outlast the dry season). Wrysk 2026-12-14. Status: on main 2026-12-14 (0eef70450, flora schema 50; a
  converted copy of "World 6 kept" waits in /build/scratch/GLOWCAP-TROOPS/converted/ for Wrysk to move). Left:
  stand code removal, the web model, one wet-and-dry probe for the capgnawers' band (their arrival and scent
  range on troops), the pick panel showing a troop's caps and health. Plan: design/glowcap-troops-plan-2026-12-14.md; decisions in
  design/flora.md "Glowcap and other fungi"; measurements in design/handoffs/glowcap-troops-2026-12-14.md.
- Vines off the steps of grassy slopes, without a hard rule: the riser between two grass levels is the grid's
  way of drawing a slope, not a wall. Wrysk 2026-12-14. Status: chosen (the ground knows its real slope; soil
  holds below 45°; vines only where it cannot), merged c8c759366 (`world.soil_hold_deg`); a vine face that loses
  its ground falls as litter. Grass hangs over gentle steps (Wrysk chose "hang", merged 72240797f). Open: the
  renderer session measured the 3070 machine 16 % fewer pictures across the vine merge (animal sensing phases
  grew); being diagnosed.
  Detail: design/handoffs/vines-on-slope-steps-2026-12-14.md; design/flora.md "Latticevine".
- Re-budget the bellwing's pigment gain for the 12-minute day. Status: not done (ledger note, unverified).
  Detail: design/bird-art-and-eco-balance-plan-2026-12-08.md "Bellwing pigment".
- Turf struggles on thin soil, so the stonecushion has its own niche. Wrysk 2026-12-08: "turf should not be
  able to grow without like close to a voxel of soil". Plainly: springturf needs most of its root box to be soil
  to start (a minimum soil share, the mirror of the stonecushion's maximum), and turf on a thin pocket browns
  off and thins in dry spells. Evidence: on the rocky terrarium (main 9302ae962) about 300 turf stands sit on
  thin soil on rock and the stonecushion stalls at 29 stands from minute ~100 to 336
  (/build/scratch/STONECUSHION-2/summary-table.md, sites/save.txt). For the rebalance to build and tune.
  Status: not started. Detail: design/bird-art-and-eco-balance-plan-2026-12-08.md "Stonecushion".
- Bellwing numbers for the rebalance (a balance dial, not Wrysk's pick). The decline fix (7cabe525b: flight legs
  climb and descend; nectar booked) holds them: at world day 16 on the planned 512 world, 18 alive against 11
  before, 9 broods against 6, 8 fledged against 3, no floater starved (4 before); the peak was 23 at day 10, then
  aged deaths. Still open: 4 lone females and 4 floating males coexist at day 16, so pairing is not complete;
  broods come every 20 days (brood_interval_s = 0.5 bio-year) against a 40-day median life, about two broods
  per female. Proposal: 0.25 bio-year if a long run still declines. Status: not started. Census:
  /build/scratch/BELLWING-DECLINE/out2/{nesting-timeline.txt,run-summary.txt} (cut at day 16 by the job cap).
- Fauna fixes: `prey_of` still counts prey refused for juveniles-only or ashore-only; riders grow slower than free
  hatchlings (11 vs 3 days to shedding). Status: unverified, not started. Detail: this entry.

## Parked
- Learned brains for animals. Wrysk 2026-10-18. Until Wrysk reopens it; every animal, colonists included, runs
  on written rules, and the brain code stays in the repo. Detail: design/behaviour-ai-2026-10-11.md.
