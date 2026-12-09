---
design_status: exploration
decision_refs: []
---

# Demo loop checklist (2026-12-07)

A tracking sheet for the weekly check-in. It lists what the first playable demo needs, in Wrysk's
words where they exist, and what is on main today. It decides nothing: every row's source is a
leaning or a call recorded elsewhere, and rows marked **not decided** are Wrysk's to settle.

**What the demo is for** (Wrysk, 2026-12-07): "a very minimal tech / core demo plus videos and screen
grabs for marketing"; "just a technical demo to showcase the game and test the core loop".

**The demo, as stated.** Roadmap §8 Q7 (2026-10-19): a finite scenario, "get the colony through its
first dry season, then keep playing". Wrysk: "its not enough for a real game but its enough for a
demo. i would try to make the scenario more complex." Direction, 2026-12-01: the next phases centre
on "the actual gameplay and mechanics to get an initial demo playable loop going".

**How the status was checked.** By reading the code on main at `ea1ac562c` (file and symbol names
below). Nothing was run or played for this sheet. "In code" means the code is there, not that it
plays well.

Status words: **in code**, **part**, **not built**, **not decided**.

## Summary

| | Rows |
| --- | --- |
| In code | 14 |
| Part | 7 |
| Not built | 7 |
| Not decided | 2 |

The five gaps that stand between today and a demo someone can sit down and play:

1. **There is no scenario.** Nothing in the colony code or the UI states a goal or carries the list
   of staged goals (rows 1, 3). No ending screen is wanted.
2. **Preparing for a dry season is decided (stock up) but not built.** Colonists drink as animals
   do; there is no water store or reserve read-out, and the amounts are not settled (rows 21, 22).
3. **The scenario has never been run end to end on the new clocks**, by a player or headless
   (rows 23, 24).
4. **Weather was not re-set for the 12-minute day**, and the dry season is a switch, not rain thinning
   into a season the player can notice (row 27). The sim also does not hold 3x yet (row 8).
5. **Cooking is a stub.** The grill is decided but not built, and the workbench makes nothing (row 15).

## The demo's scope (settled with Wrysk, 2026-12-07)

Every line is from Wrysk's answers at the check-in; the words are in `design/archive/direction-2026-12-08.md` (Colony,
Water and weather, Principles). All are working choices for the demo.

**In**
- Three colonists for the whole demo. No arrivals, no births.
- The scenario: bring the colony through its first dry season. At least one colonist alive when it
  ends is coming through; the last colonist's death is the loss. Nothing announces either: there is
  no ending to see. Play continues.
- A short list of staged goals before the dry season. It names things to do and never counts down.
- The colony's own harvesting sets the difficulty: felling too many trees, hunting out the grazers,
  killing off the Veilhounds.
- Preparing is stocking up: a food store and a cistern, the cistern filled by hauling.
- A grill the colonists build, as its own cooking station. Raw meat is eaten when hungry enough and
  feeds less.
- A workbench that makes a water carrier and a spear (a leaning, "maybe both"). Bare hands are a weak
  strike; the spear is needed to get enough food.
- The dry season is not announced. Rain thins into it, on three scales; weather is re-set for the
  12-minute day.
- Voxel models for every demo building, by material.
- Four colonist 3D models from the human concept variants (three land; four to choose from).

**Stretch, if there is time**
- Rain and fog collectors with the cistern's filter (together or not at all; first settle how water
  gets from a collector to the cistern).
- Farming, with the pests and the pesticide's poisoning.

**Out**
- Study and unlocks. A second dry season. Wells and channels. Sickness. Anything in "Not on this sheet".

**Still open**
- Nothing in the demo's scope. Colonist models: how held things and worn pieces are drawn (row 31).

## A. The scenario

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 1 | A finite scenario with a stated goal: bring the colony through its first dry season | Roadmap §8 Q7, 10-19 | **Not built.** No scenario, goal or progress state in `crates/cubarium-voxel-colony` or `game/ui` |
| 2 | How the loop is judged: at least one colonist alive when the first dry season ends is coming through; the last colonist's death is the loss. Nothing is shown: "theres no \"ending\" to see. this is just a technical demo to showcase the game and test the core loop" | Direction, 12-07 | **In code.** Colonists die for real, and no ending screen is wanted |
| 3 | The scenario is "more complex" than one squeeze, with Timberborn's progression as the model | Roadmap §8 Q7; direction 12-07 ("A and B for demo") | **Not built.** Decided 12-07: the colony's own harvesting sets the difficulty (rows 23, 24), plus a short list of staged goals before the dry season. No second dry season. No goal list or its UI exists. Goals (Wrysk 12-07, "that list works for now"), each shown once the one before is done: build a store and a cistern; build a grill; make spears at the workbench; fill the store and the cistern to a set amount; get through the dry season with at least one colonist alive. Look (Wrysk 12-07, "A is fine"): one line in a corner showing only the current goal, ticked when done and replaced by the next; no count or timer. HTML mock-up first (design/ui/round6-goal-line/). Placement (Wrysk 12-08): A, top left under the tools; the animal panel opens under it. Wording (12-08): S, the short one: "Build a store and a cistern", "Build a grill", "Make spears", "Fill the store and cistern", "Survive the dry season". After the last goal (12-08): E1, the line fades out; a leaning, not decided: in a tutorial or demo mode, a splash such as "congratulations, you may now continue" **In code** (main c3ef0f925, 12-08): the colony tracks the five goals in order (goal 4: half the first dry season's food and water, 0.96 units of meat and 11.25 L on the 512 game world; goal 5: the first dry season ends with a colonist alive) and the HUD shows the line. |
| 4 | Play goes on after the scenario without "just becoming a sandbox" | Roadmap §8 Q7 | **Not decided.** May be out of the demo |

## B. Clocks and speed

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 5 | A 12-minute day | Direction, 12-02 ("maybe do 12 and we can adjust later") | **In code** (main `3d0856204`, 12-06) |
| 6 | The first dry season 5 to 10 days in, 1 to 2 real hours, "my lean closer to 60-90min" | Direction, 12-02 | **Part.** The dry season exists (`world.climate.dry_season`, `dry_season_every_days`, `_len_days`, `_phase_days`). The terrarium preset has it every 5 days for 1 day. Not checked: what the planned 512 landform uses |
| 7 | "dry seasons should get longer and wet seasons shorter as we progress" | Direction, 12-02 | **Part.** Step knobs exist (`dry_season_len_step_days`, `dry_season_wet_step_days`). Not checked: whether any preset sets them |
| 8 | 1x, 2x and 3x on a top bar | Direction, 12-07 | **Part.** The top bar is on main (`8f8b48d5d`, 12-07: day, time, pause, 1x/2x/3x). The sim does not hold 3x yet (`.claude/ledgers/sim-3x.md`) |

## C. Colonists arrive

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 9 | Summoning unlocks on a grown world that passes a readiness check | Direction, 10-22/24 ("C was the plan") | **In code** (`readiness.rs`, `game/ui/summon_page.gd`) |
| 10 | A landing party of 3 with about 1.5 game days of food | Direction, 10-22 ("id start with 3 tbh") | **In code** (`colony_start.rs`, `provisions_per_colonist`) |
| 11 | Colonists are real sim animals: they eat, sleep, get hunted and die | Direction, 10-19 ("lets go with (A)") | **In code** (`cubarium-voxel-fauna/src/colony.rs`) |
| 12 | More colonists after the first three (births, repeat summons). "1-2 dozen for the first spike" | Direction, 10-19 and 10-25 | **In code** for the demo. Wrysk 12-07: "three probably okay"; no arrivals or births in the demo. Later, more "might" come from the ship every season or once a year (needs the design pass) |

## D. Work and building

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 13 | Jobs: fell, gather, hunt, butcher, dig, haul, build, eat, sleep | Roadmap P1 | **In code** (`jobs/`, one file each) |
| 14 | Jobs come from stations; "like a hunters rack" | Direction, 10-23 | **In code** for the hunter's rack (`stations.rs`). The only station kind |
| 15 | Meat is cooked at a grill the colonists build; cooking is a job from that station | Direction, 12-07 ("they probably shouldnt eat raw meat"; grill: "A is fine") | **In code.** Merged 2026-12-08 (main 79b472d7a): colonists build a grill (a ring of 8 stones; placeholder look until its model) and cook ordered meals there (raw meat, a little wood, 0.8 L water, ~24 game minutes each); raw meat eaten at 15 % fullness or less, feeding half; spears (wood + a rock) made at the workbench when ordered, carried by hunters; bare hands take a seedporter (~28 hits) and refuse grown grazers, a spear kills a grazer in ~5. Orders come from the colony manager or the app's edit channel only: no control in the app yet. Water carrier waits Ordering in the app **in code** (main bfa81ea50, 12-08): the colony window, centre screen (key 3, the Crafting tool, or a click on a grill, workbench or store), Crafting tab (make N or keep N, made count, who is making one, why it waits, cancel) and Inventory tab (overview and a row per store). |
| 16 | Orders: the paintbrush, beacons, the plan layer in the cyber view | Direction, 10-22 and 10-26 | **In code** (`brush.rs`, `beacons.rs`, `plan.rs`, `game/ui/colony/plan_view.gd`) |
| 17 | Buildings: store, shelter, workbench, hunter's rack, dirt pile, latrine | Roadmap P1; direction 10-25/26 | **In code** (`buildings.rs`) |
| 18 | Every demo building stands in the world as a voxel model; the model follows the material it was built from | Direction, 11-26 and 12-07 ("A. and the models so far are good, and the choice really only depends on the material used to make them") | **Part.** Decided 12-07. Models by material (wood, stone, tech) for the store, bench, rack and latrine are game files in `assets/building-models/` and read by `crates/cubarium/src/voxel/buildings.rs`. None for the grill or the cistern (new 12-07). Not checked: how the game picks a variant today, and what the shelter and dirt pile show Grill model **in code** (main 64ce1b889, 12-08): Wrysk picked the Fieldstone grill (A); the grill is a 5 x 5 ring of 16 stone cells under it. |
| 19 | Items: fruit, wood, stone, meat, a meal, water | Roadmap §8 (resources) | **In code** (`stock.rs`, plus spoil) |

## E. Getting through the dry season

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 20 | Food: meat from hunting as the staple, fruit on the side | Direction, 10-22/24 | **In code** |
| 21 | Water the colony can count on when the world dries | Direction, 12-07: "a big cistern", its own building; filled both by hauling and by collectors built as additions (rooftops, fog screens); "might require" a filter installed in it and replaced periodically, from a ship's stock at first | **In code.** Merged 2026-12-08 (main b1e166c86): a covered cistern sunk in the ground: a 3x3-cell pit 50 cm deep (~70 L) lined with the ship's film (no seepage), a stone kerb, a plank lid with one open draw hatch; colonists fill it with 5 L jugs and draw through the hatch. Timber now sheds rain (measured sawn-wood numbers). Open: liner and grate as counted ship's items; hatch size and colours (look); the pit's model Film and scrap metal **counted** (main 50ef7c6b7, 12-08): the landing's store brings 2 sheets of film and 6 pieces of scrap metal; a cistern's liner takes a sheet per square metre of lining (rounded up), a grill's grate 2 pieces; older colonies get them once on load. |
| 22 | What "prep" for the dry season is. Wrysk: the timing depends on "what prep actually looks like" | Direction, 12-02 and 12-07 ("A, stock up for now": fill a food store and a water store before it comes) | **Not built.** Decided 12-07. Amount (Wrysk 12-07, "b. and agree on showing a visual fill"): about half the dry season's needs, so the colony still forages and hunts during it. The store and the cistern show their fill on their models (water level, visible piles); no number on screen |
| 23 | An unprepared colony is hurt by the dry season inside the sitting (test scenario 1 of 4) | Direction, 12-02 ("your four suggestions sound like a good set") | **Part.** Drying, turf curing and colonist starvation are in the sim. Decided 12-08 (Wrysk, "A is good"): the dry season is a gate, "everything comes to the water": with animal thirst the lake is the only water, prey and the Veilhound pack gather at its edge, and fruit stops as the rain thins; the cistern, the food store and the spear each answer part (design/tasks/colony.md). Depends on: thirst balanced (merged 3ae4354e8, not balanced), fruit stopping (not built), a pack on the demo world. A first check (DRY-CHECK, /build/scratch/DRY-CHECK/findings.md) found no bite, but ran the terrain-only config (no Veilhound, few prey) and before thirst: rerun on the game's config once thirst is balanced |
| 24 | The other three test scenarios: felling too many trees, killing off the Veilhounds, hunting out the grazers | Direction, 12-02 | **Part.** The mechanisms are in the sim. Not run on the 12-minute day |
| 25 | Farming. "agriculture needs to be super important for the colony"; "whether or not we use it for this pass" | Direction, 12-02 and 12-07 | **Not decided** for the demo. Wrysk 12-07: it "might make it in the demo, and would have the pest/pesticide poison effect as well if so". Not built; neither are the pests |
| 26 | Progress by study | Roadmap §8 Q5; P1 leaves research out | **Out of the demo** (Wrysk 12-07, "A is fine"): every demo building is buildable from the start. Not built; not counted below |
| 33 | The lake falls in the first dry season and comes back after, with a reed that lives through it | Direction, 12-08 (via the lake planning thread, cubarium-ec): "we arent in a rush for the demo. looking good is important for the marketing goal" | **Not built.** Decided 12-08: the lake falls about 0.6 m in the first dry season (58 % of its area left, the shore 3 to 12 m further from camp) and comes back in about two game days; the siphonreed gets a rootstock that lives through it. No builder yet. Detail: design/lake-drawdown-plan-2026-12-08.md; design/water.md "The water cycle". Feeds row 23 (everything comes to the water: a longer walk to a smaller lake) |

## F. Playing it

| # | Needed | Source | Status |
| --- | --- | --- | --- |
| 27 | The world shows the dry season coming, subtly: rain comes less often into it, on three scales (short storms within a 12-minute day, rainier and drier days, a seasonal trend). No read-out says when it starts: "it should be somewhat hard to predict" | Direction, 12-07 (Water and weather; Principles) | **In code.** Merged 2026-12-08 (main 0ac1bdd3c): storms can start at any time of day; wetter and drier spells of a day or two; rain eases off over ~2 days into each dry season and back over ~1 after (30 % storm chance inside); each dry season's start shifted up to a day by the seed; its warmth eases in too. Numbers are first guesses for Wrysk to judge in play |
| 28 | Colony HUD, colonist row, notices, blocked reasons | Roadmap P1 | **In code** (`colony_hud.gd`, `notices.gd`, `colony_log.gd`) |
| 29 | The colony is saved and loaded with the world | Roadmap P1 | **In code** (`codec.rs`) |
| 30 | It runs smoothly on the map Wrysk plays (the planned 512 landform) | Direction, renderer | **Part.** The 60 pictures a second push is in flight: presenter about 40 ms a picture at the game view |
| 31 | Colonist 3D models from the human concept variants ("not the furry ones" for now; furry ones might join later as additional body types) | Direction, 12-07 | **Not built.** Wrysk: "we dont have good 3d models for them yet". No colonist rig in `assets/fine-rigs/`. Reference set (Wrysk 12-07, "looks right to me"): `art/gen/runs/colonist-look-2026-10-22/r3`, ten human settler looks. Four models (Wrysk 12-07, "make all four"): cartographer (man), botanist (woman), redsun (woman) as round 4 drew them, lichenologist (man) as round 3 drew him; chosen for outfit and character, not calling. Views: `art/gen/runs/colonist-look-2026-12-07/r4/`. Scale x32 (Wrysk 12-07, "colonist x32 yeah", after seeing the cartographer at x16 and x32: `art/gen/runs/colonist-model-2026-12-07/round-1/`). Round 2 built all four dressed and holding props (`art/gen/runs/colonist-model-2026-12-07/round-2/`); Wrysk 12-07: faces "kinda messed up", and the base model should hold nothing and wear only thin undergarments, clothes "probably" separate models attached onto the body. Two base builds to start, a man's and a woman's (Wrysk 12-07; more builds and heights later, builds that change with diet and activity). Clothes: each piece made once as a layer over the body's surface and generated to fit any build (Wrysk 12-07, "yah lets do A unless it turns out to look bad"). Hair and beards are their own pieces (Wrysk 12-07, "A, hair as its own piece. beards too."). Faces drawn on for now (Wrysk 12-08, "A for now": both methods look poor; a better face is still open). Open: held things, how the engine draws worn pieces (no attachment system exists in the fine pass today) |
| 32 | Colonists get thirsty and need water (found 12-07: nothing in the game drank) | Direction, 12-07 ("build thirst for colonists") | **In code.** Merged 2026-12-08: colonists drink about 3 L a game day (b1e166c86); weak after 0.67 game days without water, dead after 2. Cooking water comes with the grill |

## Not on this sheet

Kept out because the sources put them after the first slice: the Core and artifacts, the tech tree,
ore, the terraforming mode, moods and society, pests and the new bird, prelanding. Art quality is
also left out: `design/art-direction/standing-picks.md`, "Fine models" says fine models are "demo assets", but no list of which ones the demo
needs exists.

## Week by week

| Date | In code | Part | Not built | Not decided | Note |
| --- | --- | --- | --- | --- | --- |
| 2026-12-07 | 14 | 7 | 7 | 2 | First sheet. The week's work was render speed, models and ecology; no row here moved. Decided at the check-in: rows 2, 3, 12, 15, 18, 21, 22, 27; row 31 (colonist models) added; row 26 (study) cut from the demo. Later the same evening: the five staged goals and their one-line look (row 3), half the dry season's needs shown as a visual fill (row 22), a stone cistern (row 21), the grill's grate (row 15), and for colonists x32, base bodies in two builds with clothes, hair and beards as separate pieces, and one head to be shown two ways (row 31). Merged: the littershredder at x32 and the frondgrazer's welded rig (sizes, not rows) |
