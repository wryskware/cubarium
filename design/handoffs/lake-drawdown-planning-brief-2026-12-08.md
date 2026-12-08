---
design_status: proposal
last_reviewed: 2026-12-08
decision_refs: []
---

# Brief for a planning thread: the lake falls in the dry season

Written by the design-review thread (cubarium-b2) on Wrysk's instruction, 2026-12-08.

## Your job

You are a **planner**, working with Wrysk in conversation. You are not an orchestrator: you build
nothing, merge nothing and run no packages. You end with a plan Wrysk has agreed to, and, only when
Wrysk asks, handoff documents for builder threads.

Wrysk's instruction, word for word: "start a new thread (interactive) with the brief. fable high. ask it
to come up with a plan and consider the consequences. ask it to get a competing plan from astra as well.
and do the cheap test if it wants. it should stay a planner however, not an orchestrator."

1. Read what is listed under "Read first", then say back to Wrysk in a few lines what you understand the
   wanted thing to be, plainly, as a player would see it.
2. Make a plan and think its consequences through (the list below is a start, not the whole of it).
3. Get a competing plan from Astra through codex-lane's `dispatch` (family name `astra`, high effort).
   Give it the facts and Wrysk's words, not your plan, so its plan is independent. Then compare the two
   for Wrysk: where they agree, where they differ, and which you would take on each difference.
4. Bring Wrysk the choices one at a time, in the thread and through
   `/home/wrysk/wryskware/corgi-inbox/corgi-inbox ask`. Wrysk said this "has a lot of ways we can do it",
   so expect to ask before you settle: they want to be asked, not to be handed finished judgement calls.
5. The cheap test is yours to run if you want it (see "The cheap test"). Nothing else runs.

## What Wrysk said

- On the gate for the first dry season (decided the same day: "everything comes to the water", recorded
  in `design/tasks/colony.md`): "C is smart too and totally makes sense because the stream stops flowing
  and the Core maybe was filtering it or something? either way its stagnant now."
- "also i think we should revisit how much water actaully leaves the map during the dry season. like id
  prefer if the lake went down on the order of a meter or so even. maybe thats too far. its gonna take
  some ecological rework too for the plants that live along the shore so that they can survive as well
  as the algal film. changing the ecology to survive large changes in the shoreline is a big lift and has
  a lot of ways we can do it, so if we go this direction, ill want to start a new thread for it rather
  than doing the work here".
- Earlier the same day, on wells: "if we do have wells, we might need to change the ground to have more
  porous layers instead of going from soil straight to bedrock."

The fall of about a metre is a leaning ("maybe thats too far"). Bad standing water is a leaning. Neither
is decided.

## What is known (check each before you rely on it)

- **The Core is canon direction.** Its pump is the spring; the seasons are its maintenance cycle, when it
  circulates less water; dry seasons worsen as it fails; repairing it caps the game. Closed-budget worlds
  recycle water through the atmosphere, cloud, aquifer and Core stores. See `design/game-pillars.md`, "The setting",
  "The Core" (a frozen log: read it, add nothing to it) and `design/water.md`.
- **Today the dry season barely moves the water.** On the 512 map (64 m square, voxel 0.125 m) the lake is
  about 810 m2 and the free water about 809 m3, so the lake averages about a metre deep. Through the first
  dry season the water table fell from 3.109 m to 3.089 m and the lake area from 810.9 to 810.3 m2; the
  world's free water fell by about 30 m3. Measurements: `/build/scratch/WATER-TABLE/out/`.
- **The scale of a metre.** The aquifer is one head number with porosity 0.35 over about 4,096 m2, holding
  about 4,457 m3. A metre of head is about 1,430 m3 from the ground, plus the lake above the new level:
  roughly 2,000 m3 against the 30 m3 that moves today, in a dry season 2.5 game days long (a game day is
  12 minutes). All the rain of days 0 to 6.2 was about 73 m3.
- **The ground does not let a lake follow the water table.** Seepage is permeability x pore x 0.25 m:
  soil 0.0175 m/s (0.27 L/s through one cell face, coarse sand), rock 5e-6 m/s (0.06 L a game day through
  one face). 86 % of the land has rock at the water table. A well shaft in rock yields 1 to 6 L a game day.
  The parked plan for this is `design/wells-ground-plan-2026-12-08.md` (soil seepage, a porous middle
  layer, wells). The design-review thread's view is that it and this are one piece of work; you judge.
- **The first dry season** starts about game day 6.2 and lasts 2.5 days. Wrysk's direction is that dry
  seasons get longer and wet seasons shorter as the game goes on.
- **The roadmap already lists this crash**: drawing water, "the wetland edge dies in the dry season"
  (`design/colony-sim-roadmap-2026-10-19.md` section 2.1), with siphonreed needing settled standing water.
- **A run on the wrong settings misled this morning.** "Their world" is `config/desktop/terrarium-512.toml`
  with the stacked terrain at 512x256x512, never `terrain-stack-512.toml`, which founds almost no animals.

## Consequences to think through

- Where the water goes and how it comes back: which store takes it, at what rate, and what the return
  looks like. A fast return is a flood (a flood has wrecked a display world before).
- How the lake and the stream follow the falling level, and what the ground must become for that.
- How far the first dry season should fall, and how the fall grows over later ones. A lake a metre deep
  on average is pools after a metre's fall: is that wanted late in the game, and does the lake basin on
  colony maps need a deeper middle?
- The shore: plants that need standing water, the algal film, the bare bed that appears and floods again.
  The ways shore life could survive (die back and return from seed or root, follow the water down, reach
  the falling table with roots, belts by height) and what each costs.
- Animals: thirst is in the sim and being balanced now, in one ecology pass with the rimling and the
  skewgaze (thread cubarium-bb). What a moving shore does to that pass, and whether the pass should wait.
- Colonists and the demo: distance to water, the cistern, the wells, building on the exposed bed, and
  whether any of this belongs in the first demo or after it (demo scope: 
  `design/demo-loop-checklist-2026-12-07.md`, owned by thread cubarium-92).
- Standing water going bad, as a possible second gate. Sickness is outside the demo's scope today.
- Cost: the GPU water and sleeping water when the whole lake moves, the 3x sim target, save formats.
- What Wrysk would see at each stage, and what could be shown early.

## The cheap test

One headless run that forces the water table down by 0.3, 0.6 and 1.0 m on the game's 512 settings and
records what the lake, the stream and the shore plants do today. It shows the size of the ecology work
before Wrysk commits. Run it only if its result would change the plan. It goes through labd like every
run (AGENTS.md hard limits 2 and 3; say the total card time before you submit), and a worker may write and
submit the job for you. That is the one run this thread makes.

## Read first

- `/home/wrysk/wryskware/cubarium/AGENTS.md` (loaded), `WORKING_POLICY.md` "Ecology and simulation code".
- `design/water.md`, `design/wells-ground-plan-2026-12-08.md`, `design/tasks/colony.md`,
  `design/tasks/ecology.md`, `design/ecology.md` for the shore plants.
- `/build/scratch/DRY-CHECK/findings.md` (read the correction at its top).

## What you leave behind

- A plan document under `design/` marked as a proposal, short enough for Wrysk to read in one sitting,
  with the competing plan's differences noted. Decisions Wrysk makes go into the design document for
  their topic in a few plain lines, and lasting work into `design/tasks/`.
- Working notes in `.claude/ledgers/lake-drawdown.md`: state only, written at stopping points.
- No code, no merges, no workers other than for the cheap test and the Astra plan.
