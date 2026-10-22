# Colony orders: brainstorm (2026-10-22)

Exploration only; nothing here is decided. The seeds are Wrysk's: the player is the colonists' AI, drones
mark things, and painting replaces rectangles. Astra's independent set lands in
`design/7_Research/astra-colony-orders-brainstorm-2026-10-22.md`. Look and UI style stay his; this is about
interaction, information and fiction only.

## The frame: the player is the colony's AI

- It came down with the colonists (a lander's mind; its name is open). It advises and organises; it
  doesn't own them. That's the reason they can say no.
- Its reach is physical. It sees through drones and relays, and acts by putting things in the world.
  Signal range is a progression lever (Surviving Mars' drone hubs). Outside range, colonists act on their
  own judgment and the AI's map goes stale.
- Refusals come in its voice, built from the sim's blocked reasons plus fear, needs and temperament:
  "Teo won't cross the ridge. Veilhound scent this morning, and he's shy."
- A lore hook, his call: when the colonists dig down to the Core, the AI recognises something. Same
  makers? The Core answers it? It fits "told slowly".

## Ideas

### 1. Brush and marker drones (his idea, developed)
- **Do:** pick a job, paint with a soft brush (size on the wheel or the bumpers). Gamepad: stick cursor,
  trigger paints.
- **See:** the stroke appears at once as the AI's faint intent. Drones fly out and lay real marks in the
  world (tags, stakes, paint) at drone speed. Colonists act only on real marks.
- **Smart brushes:** "fell" painted over a forest tags only grown trees; "gather" only fruiting stands;
  "dig" takes one layer per pass, like sculpting down.
- **Scale:** drone count and battery are command throughput, a progression lever.
- **Sim needs:** drones as flying bodies with a route and a mark queue; marks as world objects;
  designations born from marks, not from the click.
- **Risk:** latency. A mark far away takes a while. Drones fly straight and well above walking pace, so a
  mark nearly always lands before a colonist could walk there.
- **From:** Factorio's construction bots, Dungeon Keeper's tile marking.

### 2. One brush, the verb comes from the target (a variant of 1)
- **Do:** there's no job picker. Paint over trees and it's fell; over fruiting stands, gather; over rock
  or soil, dig; over an animal, hunt. A held modifier overrides it (gather the dead wood, not fell).
- **See:** each marked thing shows its verb as it's tagged.
- **Removes:** the tool bar entirely. Building stays a separate placement mode.
- **Risk:** ambiguity on mixed ground (a stand on a dig face). The modifier and a preview handle it.
- **From:** Black & White's context hand, Tiny Glade's single brush.

### 3. Beacons
- **Do:** place a few physical beacons; a drone carries each one out and plants it. Each has a job, a
  radius and an optional "until" (fell until 20 logs are stored; dig 3 m down). Drag a beacon and it
  leaves a trail, for a tunnel or a path.
- **See:** a handful of lights in the world: the colony's intentions at a glance, and at night too.
- **Colonists:** work outward from the beacon, nearest first; crew size is set on the beacon.
- **Scale:** good for 100 colonists, since one beacon holds a crew. Beacon count is the AI's bandwidth.
- **Sim needs:** a beacon object (job, radius, stop condition, crew cap); a designation that grows
  outward instead of a fixed box.
- **Risk:** imprecise for exact shapes; fine for clearing and gathering, weaker for a careful dig.
- **From:** From Dust's totems, Pikmin's whistle, Kingdom's coin drops.

### 4. The plan layer (the AI's model of the world)
- **Do:** switch to the AI's view and sculpt the future: lower the ground here, a wall there, that tree
  gone, a store placed. There are no verbs; you edit the plan.
- **See:** the plan as ghosts over the real world.
- **Colonists:** the job list is the difference between the world and the plan, worked in their own
  order.
- **Bonus:** the AI's model knows only what colonists have seen and studied. Unknown ground is blurry in
  the plan, which ties into progress by study.
- **Sim needs:** a plan volume (target materials per cell) and a diff into designations.
- **Risk:** it's the heaviest to build, and a big plan can hide what's actually happening now.
- **From:** Factorio's ghosts, From Dust's and Godus's sculpting.

### 5. Standing needs, painted limits
- **Do:** set standing goals ("keep 40 meat", "shelter for everyone by dusk", "30 logs") and paint only
  the limits: groves never felled, prey never hunted young, the ridge off limits.
- **Colonists:** choose their own targets for a need (nearest grove, best prey). Direct marks remain for
  exceptions.
- **Why:** routine work shouldn't need painting, and the interesting choices become what to protect.
  It fits "shape situations, not behaviour".
- **Scale:** the best at 100 colonists.
- **Sim needs:** stock thresholds; a target chooser per need (mostly today's nearest-first); protect and
  avoid zones that the assignment pass and routes read.
- **Risk:** it's less tactile, and it can feel like a spreadsheet unless it's shown in the world.
- **From:** Frostpunk's laws, Banished's and Anno's quotas.

### 6. Offers (what an order means, not how it's given)
- **Each mark has a weight,** a priority the AI offers. Colonists weigh it against fear, hunger and
  temperament: the bold take the far hunt, the shy gather near home.
- **Refusal is native:** "Nobody took the ridge hunt. It isn't worth the Veilhound risk to them."
- **Works with:** any of 1 to 5 as the input.
- **Sim needs:** a priority on each designation; a take/refuse rule in the assignment pass reading
  danger, needs and the three temperament traits; the refusal reason recorded.
- **Risk:** tuning, and it's opaque unless the reasons are shown well.
- **From:** Majesty's bounty flags.

### 7. Crew chiefs on the radio
- **Do:** pick a few colonists as chiefs. Give a chief an area or a goal; the chief runs a crew. Direct
  calls come from a small wheel: "with me", "everyone home", "hunt that".
- **See:** short spoken lines back from colonists, including refusals.
- **Scale:** chiefs carry it to 100.
- **Sim needs:** a chief role and crew membership; spoken-line events.
- **Risk:** too much micromanagement if chiefs are weak; the lines need writing.
- **From:** Pikmin, Overlord's minion sweep, Observation and Event[0] (the station AI you play).

## Traps in the seeds
- **Drone latency.** Above: fast straight flight, and the intent layer shows at once.
- **Brush precision for building.** Buildings need snapped placement; the brush is for areas.
- **Painting at 100 colonists.** Painting every job doesn't scale; standing needs (5) carry the routine.
- **Drones in the ecosystem.** Do animals flee drones? It's fun (a drone could flush prey) but it costs
  sim work. His call.

## My suggestion (for discussion)
**1 + 2 as the hands, 6 as what an order means, 5 later for routine work.** One brush with the verb
taken from the target, drones that lay the marks, and colonists who weigh each mark against their fear
and temperament, with the AI saying why. Beacons (3) are the strongest alternative to the brush if
painting feels fussy in play.
