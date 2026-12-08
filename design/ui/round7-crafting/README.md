# UI round 7: the crafting panel (options for Wrysk)

Exploration only. Nothing here is built in the game, and every look is Wrysk's call.

What it is in the game: the ordinary crafting-station panel. Select the grill or the workbench and its panel
lists what it can make. Each recipe shows what it takes and how long. Under the recipes are a count with − and
+ and the queue: how many are ordered and made, the one being made now, and what is missing when it waits.
Wrysk, 2026-12-08: "id generally consider it like another crafting interface akin to workbench but with
different recipies". So this is **one panel, the same for every crafting building**. The grill and the
workbench differ only in their recipes.

- Page: `index.html`, opened from disk with no server. The fonts come from the same web kits rounds 5 and 6
  use. The bar on the left switches the building, the placement, the ordering, the workbench's second recipe
  and the working state.
- Shots: `#shot=variants` (every placement for both buildings, plus N2 waiting, on one 1920 × 1080 picture),
  `#shot=states` (every working state at 1:1, in placement A's panel), `#shot=a|b|c` (one placement at 1:1).
  Add `&b=bench`, `&ord=n2`, `&w2=on`, `&s=none|work|w_meat|w_wood|w_water|w_stone|w_free|done`, `&tags=off`.
- Pictures (not in git): `/build/scratch/CRAFT-PANEL/craft-panel-variants.png` and
  `/build/scratch/CRAFT-PANEL/craft-panel-states.png`, taken with headless Chromium.
- Background: round 6's `../round6-goal-line/assets/world-5-opening.jpg`, used in place, not copied.
- The HUD around the panel is the colony HUD as the game builds it today, drawn as round 6 draws it.
- The white tags ("needs sim work", "not in the game") are page chrome, not part of the look.

## What selecting a building does in the app today

Nothing. A click in the world picks only an animal (`game/main.gd` `_on_clicked` opens `inspect_panel` with an
animal id). The inspect panel shows only animals (`game/ui/inspect_panel.gd` queries `"animal"`). Buildings
are placed from the plan view and cannot be picked afterwards.

The app has no grill anywhere: it is missing from the plan view's buildings, `BUILDINGS` and `PLAN_TOOLS` in
`game/ui/colony/colony_words.gd`. The workbench is listed there. The sim takes orders on the edit channel
(`{"colony":{"op":"craft","building":ID,"count":N}}`), but no control sends them yet.

## The panel (the same in every option)

It uses only parts the spec already decides (`design/ui/design-language.md`):
- the bracket frame on the 82 % dark backing;
- chrome labels in the labels colour;
- the selected-row look for the picked recipe;
- keycaps for − and +, the main button (Order) and second buttons (Cancel, Close, Go to);
- round 4's checkbox, and the small dot row for progress;
- chips for what has been brought.

The parts, top to bottom:
- **Recipes.** One row per recipe: a 9 × 9 glyph, the name and the work time, with what it takes on a second
  line.
- **Order.** N1 or N2 (below).
- **Queue.** Ordered and made. The one being made: which one, by whom, and a quiet dot row. The ingredients
  already brought to the station have a tick; a missing one has a dash in warm.
- **Waiting.** The reason, in warm (the spec's colour for warnings), in the plan view's wording "Waiting ·
  {why}". Red stays only for blocked and refused.

The recipes, from `design/parameters.md` (`fauna.settlement.*`; one sim second is two game minutes):

| Building | Recipe | Shown as | From |
|---|---|---|---|
| Grill | Meal | Raw meat 1 · Wood 0.03 · Water 0.8 L · 24 min | `units.meal` 0.05 = 1 meat portion; `meal_wood` 0.025 ÷ `units.wood` 0.84 = 0.03 log; `meal_water_m3` 0.0008; `cook_s` 12 s |
| Workbench | Spear | Wood 1 · Stone 1 cell · 40 min | `spear_wood` 0.84 = 1 log; `spear_stone` 1 cell; `spear_s` 20 s |

## Options

| Switch | Options |
|---|---|
| Placement | **A In the inspect panel.** Selecting the building opens the inspect panel under the tools, where the animal panel opens in the colony HUD today: the kicker "Building · #7", the name as the title, then the panel, and Close. *The app would need* building picks in the world view (a pick id for buildings, not only animals), the inspect panel to take a building as well as an animal, and a building query (its kind, whether it is complete, its order: remaining and the inputs held). **B A card beside the building.** A small bracket frame beside the building in the world, joined to it by a dotted leader. The white corners stand in for the game's highlight. *The app would need* the same picks and query, plus the building's screen position every frame so the card follows the camera, and a rule for keeping the card on screen. **C One colony list.** A new tool row, Crafting, with the proposed key 3 (after Build 1 and Beacon 2), opens one frame. Every crafting building is listed down the left with a one-line status, and the picked building's panel is on the right. Go to moves the camera to it. *The app would need* a list of the colony's buildings with their orders (the colony reply may carry this), a fifth tool row, and a camera move to a building. No world picking is needed. |
| Building | **Grill** or **Workbench**: the same panel with different recipes. |
| Ordering | **N1 Make N.** "Make [− 3 +] Order". This adds N to the building's order, which is exactly what the sim takes today (`craft::order` adds to `remaining`). **N2 Keep N in the store** (needs sim work). A checkbox "Keep [− 4 +] in the store": colonists make more whenever the store holds fewer. The queue section becomes "Store": how many there are now and how many are being made. |
| Workbench's second recipe | **Spear only**, or a **greyed water-carrier row** at 40 % opacity, tagged "not in the game", to show that one building holds several recipes. |
| Working state | Nothing ordered; 3 ordered, one in progress; waiting: no raw meat / no wood / no water / no stone / nobody free; all made. Only the states the recipe can hit are offered (the workbench has no meat or water). |

## My inventions (wording, amounts, states)

- **Wording.**
  - "Building · #7"; "built"; "Recipes", "Make", "Order", "Queue", "Store", "Cancel", "Close", "Go to",
    "Crafting", "every crafting building", "Esc closes".
  - "Ordered 3 · made 1"; "Making meal 2 · colonist 419"; "All 3 made." and "They are carried to the store.".
  - N2's lines: "Keep 4 in the store", "1 in the store · making 3 more", "4 meals in the store." and "More
    are made when it has fewer.", "Not kept. 1 meal in the store.".
  - "Raw meat" for the meat lot (the app's carried-item word is "Meat").
  - The waiting reasons: "no raw meat in the store", "no wood in the store", "no water in the cistern" and
    "no stone in the store". The app has only "the materials are missing". "nobody is free" is the app's own
    `no_colonist_free`.
  - The rail's job "craft": the app has no verb for it.
- **Amounts.** The app words a carried item as "{Item} {n}" in its own units (a log of wood, a portion of
  meat, a stone of 8 cells, a water load of 10 L), with one decimal under 1. That reads "Wood 0.0" for the
  meal's wood and "Stone 0.1" for the spear's head. So the page shows "Wood 0.03" (two decimals), "Water
  0.8 L" (litres) and "Stone 1 cell" (cells). The work times are in game minutes for one colonist.
- **States.** "Made" is a count the app would keep: the sim keeps only `remaining` and the inputs held. Cancel
  needs sim work: the sim can add to an order but not take it back. The current colonist and the progress
  fraction need the sim to report the crafter and the time worked.
- **Glyphs.** The grill, meal, spear, water carrier and crafting glyphs are placeholders.

## Not covered by the spec

- The colour of a waiting order: I used warm, as the spec's colour for warnings.
- A count stepper (− n +): I made it from two keycaps around a 23 px number.
- How a building is highlighted in the world when it is selected.
- A leader line from a card to a thing in the world.
- Gridlite's web kit has no minus sign, so the keycap shows a hyphen. The bought font has one.
