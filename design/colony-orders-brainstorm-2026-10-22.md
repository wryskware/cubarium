# Colony orders: brainstorm (2026-10-22)

Exploration only; nothing here is decided. The seeds are Wrysk's: the player is the colonists' AI, drones
mark things, and painting replaces rectangles. Astra's independent set lands in
`design/7_Research/astra-colony-orders-brainstorm-2026-10-22.md`. Look and UI style stay his; this is about
interaction, information and fiction only.

## Wrysk's reactions (2026-10-22)
- He read the ideas as one combined design and liked it that way.
- **Beacons (3):** "really good".
- **Plan layer (4):** "definitely how building and digging should work". His look for it: a virtual
  cyber/synth model of the world, everything drawn as outlines in glowing cyber colours (blue, purple and
  so on), with bloom and scanlines as post-processing shaders.
- **Offers (6):** "agree with 6 completely".
- **Crew chiefs (7):** out ("the only one im not really feeling").
- **The rest (1, 2, 5):** pick and choose as they fit.
- **Astra's set:** "meh".
- **Study is a job too:** colonists study the ecology to unlock things.
- **Stations (2026-10-23, after the landing food runs out).** Asked whether he posts food work (with a low-food
  warning) or sets a standing "keep N meat" rule, he took "A now, B later", then: "something still feels off about it.
  like maybe it makes more sense to have designations or jobs for colonists. or it could be done via stations - like a
  hunters rack or whatever and someone will do it (preferably whoever has the most hunting / fighting skills) because
  its an open job role, rather than directly having to assign roles to a colonist. the rack also can proxy for
  equipment (and even costume) for the role." On the proposal (you build a hunter's rack; it opens a hunter post while
  the store is under its "keep this much meat" dial; the best-suited free colonist takes it, picks up gear and outfit
  there, and returns it when the store is full; the low-food warning and painted hunt orders stay): "probably need an
  upgrade path so that stations support more than a single worker as we progress, otherwise we'll be overrun with
  stations everywhere, but i think this sounds workable." So standing needs (idea 5) live on stations in the world,
  stations have upgrade levels that add posts, and the same pattern carries cooking, study and building later.

## Combined model (working draft)
- **Two views.** The world as it looks, and the AI's model (his cyber outline look).
- **In the world:** the brush, with the verb taken from the target, for one-off touches (fell this, gather
  that, hunt it, study it). Beacons for ongoing work in an area (radius, stop condition, crew size).
- **In the model:** building and digging. You sculpt the future as ghosts, and the jobs are the
  difference between the plan and the world.
- **Drones** plant the beacons and lay the marks.
- **Every order is an offer** (6). Colonists weigh it against fear, hunger and temperament, and the AI
  says why someone refused.
- **Standing needs** (5) come in later for routine work, if they fit.
- **Study:** a brush mark on a specimen, or a study beacon on a habitat. Colonists go and observe;
  results feed the field guide and unlock projects.
- **The model shows only what the colony knows** (Wrysk, 2026-10-22: "yeah B"). On landing the AI knows
  the surface shape; rock underneath is unknown until it's dug or scanned; unstudied species show as
  unidentified. The Core can't appear in the model until someone reaches it.
- **Survey beacons** slowly scan the rock beneath them (his idea).
- **Beacons can observe wildlife,** but an ecology specialist has to review the data to learn from it.
  The AI works out basic things on its own, such as what an animal looks like. His words: "i think it
  takes an ecology specialist to review the data. maybe some basic stuff the AI can figure out on its
  own, like what they look like of course."
- **Specialists learn by doing** (Wrysk, 2026-10-22). Normal mode starts with at least one colonist
  trained in some ecology work; custom or harder modes may start with different specialisations. His
  words: "learn by doing. normal mode will start with at least one colonist trained in some ecology
  work. later, custom or harder modes might have different starting specializations". My reading, his
  to veto, confirmed by him: every trade (hunting, digging, building, study) grows with practice ("every
  trade improving with practice is correct").
- **Offers are priority dots** (Wrysk, 2026-10-22: "lets start with A"). Every mark, beacon and plan piece
  has a few dots, normal by default, changed with the wheel or the bumpers on what you point at. More dots
  and colonists accept more risk and hunger. Rewards backed by real stock wait in the backlog (backlog
  §26).
- **The brush takes the job from what you paint** (Wrysk, 2026-10-22: "id prefer A"). When the target has
  more than one job (a fruiting tree: fell, gather, study), a ring opens at the cursor to choose. His
  words: "if the intention is ambiguous, we can show a ring at the cursor to choose the action. that way
  we arent limited to only one action per entity". My call, his to veto: the ring opens once at the start
  of a stroke and its choice holds for the whole stroke.
- **Wildlife notices drones and beacons** (Wrysk, 2026-10-22: "start with B for sure"). Prey nearby startle
  and then settle, as they do round a resting predator, so where you put things matters.
- **Planned next, if it isn't a huge lift: reactions by sense** (C). His examples: animals mistake a drone
  for a bellwing and try to eat it, destroying it; a loftstrider or grazer tramples a beacon; Veilhounds
  attack ones that are too noisy. His words: "idk, exactly but we'll figure out the reactions." Sim need:
  drones and beacons become bodies with a sensory signature (sight, sound, smell) that can be destroyed,
  so they need replacing.
- **How the AI explains** (Wrysk, 2026-10-22: "C works"): both. A mark in the world over the colonist or
  the order, with its line on hover, and a log in the AI's voice that keeps the history; clicking a line
  moves the camera there. Four cases stay distinct: not delivered, impossible, interrupted, refused.
  How the marks and the log look is his.
- **First slice / next split** (Wrysk, 2026-10-22: "yeah sounds fine"). First: brush + ring, priority dots,
  marks + AI log, gather/hunt beacons, model view for build and dig (interim outline look until his cyber
  look lands), drones as a simple straight flight (an order activates when its drone arrives; wildlife
  ignores them). Next: reactive drones and beacons, survey beacons and the knowledge-limited model, the
  study and review jobs, skills by practice, standing needs.

## The frame: the player is the colony's AI

- **Updated 2026-10-22** (Wrysk, relayed by the colony-sim session): colonists never land on a freshly
  founded world. Terrarium mode grows the world; when it's advanced enough you can summon the colonists'
  ship, or start colony mode from any saved checkpoint, a starter world or your own. In his words, the
  player AI "you were there already kindof observing maybe?". So the AI arrives first and observes;
  the colonists come later.
- **What that means for orders (my proposal):** the AI's observations from the terrarium years become an
  archive. On landing, the model already knows the surface and what each species looks like; the deep
  knowledge waits in the archive until an ecologist reviews it, which makes reviewing the archive the
  ecologist's first job.
- It advises and organises; it doesn't own the colonists. That's the reason they can say no.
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
