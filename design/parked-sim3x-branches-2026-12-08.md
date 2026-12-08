# PARKED (sim-3x thread, 2026-12-02 to 12-05): branches kept unmerged, for reference only

Never merge these as they stand; they predate many changes on main. Each is kept so its findings or code can
be read again if the question comes back. Moved here from the sim-3x ledger on 2026-12-08.

| Branch | Tip | What it holds |
|---|---|---|
| water-facts | 5ae2e1717 | water study facts (7 commits ahead of main on 12-08) |
| sim3x-physio | 495a53a34 | physiology split for the 3x sim; last: corpse nitrogen budget isolated from ground provisioning |
| gc-convert | 4b6469c20 | stand-to-field conversion on load, with tests (a loader for old saves: against the save rules, so parked) |
| field-probe | c98dc8bab | throwaway one-off stand-to-field conversion tool and headless ecology read; never merge |
| decide-spread | 0ceb8b94f | spreading animal decisions over ticks, with an independent test pass |
| decide-cost | 8b184b9dc | cheaper decisions: the frozen view stays frozen after a narrowed lane |

The ledger did not record why each was parked; read the branch's last commits before reviving one. Look at
decide-spread and decide-cost again if a profile of a mature world says single animal decisions are the tick's wall.
