# Pollination and carrion: plan from Wrysk's calls of 2026-10-22

Evidence: `design/7_Research/eco-waste-2026-10-22/report.md`. That report found no bugs. There are far more flowers
than pollinator visits: about 90 % of bellwing stops go to bloomcrowns, which hold 65× a vine flower's nectar. The
spare meat comes from the founding cohort ageing out together, plus a carrion scent field that no rule reads.

## Wrysk's calls (his words)

- **Carrion smell:** "oh.. definitely connect the smell sense." Hunters (the Veilhound) follow the carrion scent the
  world already lays (`scent.rs:350`). Today `perception.rs:1123` skips it.
- **Pollination:** "lets do 2 and 3."
  - 2: bloomcrowns stop being a free buffet. Their nectar is cut to a quarter (cap 0.02 → 0.005), so bellwings spread
    to the lanternberries.
  - 3: vine flowers open in clusters. One bloom spans about 30 faces and one sip pollinates the cluster.
  - Both ship as defaults.
- **Bloomcrown fruit (to consider):** "another thing to consider is whether bloomcrowns should have fruit. they could
  be like a large fruit or vegetable. like a pineapple or big corn? we'd add another lifecycle stage and generate
  image/models for it."
  - This needs a role pitch and budget first, then alien takes put to him in words. His references are pineapple and
    big corn ([[new-organisms-alien]]).
  - Art candidates follow only on his pick. The look is his.
- **Bloomcrown fruit, decided (2026-10-22):** "yeah 1 is most like what i imagined." The take is the swelling
  heart: the crown's pod swells into a plated fruit, the vanes fold back into a collar, and the seams part when ripe as
  it goes dark in near-IR. One big fruit per plant (pineapple scale, ~4 org, one per 10-h year) is my reading of his
  pick, which he hasn't vetoed. Only seedporters and colonists eat it. Visits set the crop (3 visits full, 0.2 with
  none). A small nectar trickle between flowerings keeps the bellwings fed (my call). It builds after POLLINATION
  merges. Image candidates go to him before any model. Take 4 (the drifting bladder) is saved for a future species
  (backlog §25).
- **Bloomcrown fruit look (2026-10-22):** "sheet looks good. pointed plates." Swelling #3 and ripe #5 of
  `art/gen/runs/bloomcrown-fruit-2026-10-22/` (artbook `bloomcrown-fruit-*.png`); round plates out.
- **The crown gives way (2026-10-23),** on the first in-game sheet (the pink crown stayed whole and hid the fruit):
  "i think itd basically work and read better if some of the bloomcrown petals shrank or fell off. the crown just stays
  the same in these and blocks visibility of the fruit". So after set the petals shrink and some fall, the fruit stands
  clear above a small collar by ripe, and the crown grows back after the fruit falls (FRUIT-LOOK-2).
- **Lifespans:** "lifespan shouldnt be identical for every individual.. there should be some natural variance."
  LIFESPAN-SPREAD carries this: a senescence-shaped draw, and founders with a steady population's ages.

## Packages

| package | what | lane |
|---|---|---|
| LIFESPAN-SPREAD | lifespan draw + founder ages; model first | opus-medium, running |
| SCENT-CARRION | hunters follow carrion scent to carcasses; budget prediction: uneaten carrion down by up to 160–285/h, juvenile kills down by up to 1–1.5 grazers/h | opus-medium |
| POLLINATION | bloomcrown nectar to a quarter; vine flower clusters; a per-bloom sip ledger in the census; predicted lanternberry visits per flowering 0.1–0.7 → 1–3, stand fruit ~2/h → 12–15/h, vine fruit 7.7/h → ~50/h | opus-high |
| BLOOMCROWN-FRUIT pitch | role, budget, a new life stage, 3–4 alien takes in words for his pick | opus-high, research |

Checks: a census A/B in one job on one L3 group, against the predicted numbers.
