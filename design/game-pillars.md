---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Game pillars and setting

What the game is, the world it is set in, and what sells it: Wrysk's direction, moved from
`design/archive/direction-2026-12-08.md`. A leaning, like the rest of this page; nothing here is decided by the ledger.

## What the game is

- **Subtlety is a central motif: the game rewards watching the world.** It encourages players to observe their
  environment rather than build out the best colony infrastructure or minmax graphs and dials. Where the world
  can tell the player something, prefer that to a counter or a dial; it is fine for a sign to be subtle.
  Tutorials and playthrough videos will help players who need it; this is not that genre of puzzle game. The
  first application is the dry season: `design/weather-and-year.md`, "The dry season's arrival", and
  `design/colony.md`, "The first demo".
- **Colonists can enrich the world.** The world should not necessarily be better off without the colonists:
  they can enrich it and make a fuller world that is more fun to watch. Stewardship should offer positive
  possibilities for the living world as well as consequences for extraction. The mechanics are open.
- **New organisms are alien.** A new organism is pitched by its ecological role, then as alien takes on it; the
  real-world analogue is only the plausibility argument (a parasitoid wasp was turned down as boring and not
  alien). Options that tie into existing species are preferred.
- **The game starts with a scenario on a fully grown world** (Wrysk, 2026-12-10): "the game definitely starts
  on a fully grown world. world growing and observation before-hand will exist but its a mode that gets unlocked
  after playing through your first scenario in the world." The scenario opens with the colony's AI waking as the
  colonists land: `design/colony.md`, "Arrival and population", and `design/ui/drone-hud-plan-2026-12-09.md`.
- **The scenario leans toward a role-playing game** (a leaning, the same message): "i wonder how much of this
  scenario mode will be colony sim vs rpg. im leaning towards giving it a strong rpg feel (role play as the ai).
  while later modes unlock more of the sandboxxy modes." How much of it is colony sim and how much role-play is
  open.
- **The game should run on Macs, eventually.** The gaps found on the first Mac build are on
  `design/tasks/performance.md`.
- **The look is Wrysk's.** The binding art document is `design/art-direction/Cubarium_Art_Direction_v0.1.md`;
  the authoring pipeline is `design/game-art-workflow.md`; the standing picks are in
  `design/art-direction/standing-picks.md`.

## What sells it

- **Art, attachment to the alien species, and local stories.** A big selling point is the artwork and how
  relatable the alien species are, along with story building in an isolated world. That is another reason real
  artists are a must-have: Wrysk intends commissioned art to replace generated assets, and the art direction
  stays Wrysk's. Funding context: `design/handoffs/prelanding-gameplay-2026-10-26.md`.
- **Veilhound clips as webpage material** (a leaning, nothing made or chosen): the transitions, walk and upright
  films under `art/gen/runs/veilhound-fine-2026-12-06/` and the rig's clip previews under
  `art/gen/runs/veilhound-rig-2026-12-06/`.

## The setting

- **An asteroid belt round a red dwarf.** Each asteroid is its own micro world with its own closed web, and
  somehow there is gravity and air: the physics is hand-waved on purpose. Each map is one asteroid. The
  red dwarf's light shapes the biology (near-IR flowers and lures: `design/flora.md`, "Flowers, fruit and
  pollination").
- **The Core.** An ancient race's machine inside each asteroid explains the pumped spring, the gravity and the
  air. It reads as natural until colonists dig deep enough; ambient pieces never show machinery. In the colony
  game the colonists find it, study it and can damage it; in a terraforming mode on a bare asteroid, waking it
  could be the first goal. The dry season may be the Core doing a maintenance cycle and circulating less
  water, which could fit progression: eventually the Core would break and have to be rebuilt to bring back the wet. How the cycle
  plays over a game: `design/weather-and-year.md`, "The Core's dry and wet cycle over the game"; the long game
  and the dig toward the Core: `design/colony.md`, "The game"; the spring it pumps: `design/water.md`.
