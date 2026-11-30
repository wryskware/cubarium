"""Round 1 candidates (BUILD-MODELS, 2026-11-26): three designs for each of the six subjects.
None is picked; the look is Wrysk's. See `voxlib.py` for the frame and the parts.

One cell = 0.125 m. A colonist is 8 cells tall, about 2 across. The anchor (0, 0, 0) is the air
cell over the origin face; the front faces -z.
"""

from voxlib import Model


# --- 1. store ---------------------------------------------------------------------------

def store_a():
    m = Model("store-a", "Cargo pods",
              "the landing's own fabricated supply crates, stacked and reused as the store; "
              "assumes the ship brought them")
    # bottom crate 6 x 3 x 4, top crate 4 x 3 x 4 set back on it, ribs on the edges
    for (x0, y0, z0, x1, y1, z1) in ((0, 0, 0, 5, 2, 3), (1, 3, 0, 4, 5, 3)):
        m.box(x0, y0, z0, x1, y1, z1, "fab")
        for x in (x0, x1):
            for z in (z0, z1):
                m.column(x, y0, y1, z, "fab_dark")
        m.box(x0, y1, z0, x1, y1, z0, "fab_dark")
        m.box(x0, y0, z0, x1, y0, z0, "fab_dark")
    m.box(1, 1, 0, 4, 1, 0, "glow_cyan")       # the lower crate's status strip
    m.put(2, 4, 0, "glow_cyan")
    m.put(3, 4, 0, "glow_warm")                # one latch light
    # a sack and a stone lot beside it
    m.box(6, 0, 0, 7, 1, 1, "sack")
    m.box(6, 0, 2, 7, 0, 3, "stone_dark")
    m.put(6, 1, 3, "stone")
    return m


def store_b():
    m = Model("store-b", "Timber lean-to shed",
              "an open-fronted plank shed on corner posts under a sloping roof, the stock "
              "visible inside; assumes local timber and that the store is a walk-in place")
    W, D = 7, 5          # x 0..7, z 0..5
    m.box(0, 0, 0, W, 0, D, "timber_dark")                 # the deck
    for x in (0, W):
        for z in (0, D):
            m.column(x, 1, 8 if z == 0 else 6, z, "timber_dark")
    for z in range(0, D + 1):                              # side walls up to the roof line
        top = 8 - round(z * 2 / D)
        for x in (0, W):
            for y in range(1, top):
                if z not in (0, D):
                    m.put(x, y, z, "timber" if y % 2 else "timber_light")
    for x in range(1, W):                                  # back wall
        for y in range(1, 6):
            m.put(x, y, D, "timber" if (x + y) % 3 else "timber_light")
    for z in range(-1, D + 2):                             # roof, a plank course per row
        y = 9 - round((z + 1) * 3 / (D + 2))
        for x in range(-1, W + 2):
            m.put(x, y, z, "timber_light" if z % 2 else "timber")
    # inside: sacks, a log stack (ends facing out), stone blocks
    m.box(1, 1, 2, 2, 2, 4, "sack")
    m.put(1, 3, 3, "sack")
    for x in range(3, 6):
        for y in range(1, 4 if x == 4 else 3):
            for z in range(2, 5):
                m.put(x, y, z, "timber_light" if z == 2 else "timber")
    m.put(4, 2, 2, "timber_dark")
    m.box(6, 1, 1, 6, 1, 2, "stone")
    m.put(6, 2, 2, "stone_dark")
    return m


def store_c():
    m = Model("store-c", "Earth granary",
              "a round packed-earth bin on a stone footing under a woven cap, with a small "
              "front hatch; assumes stock is sealed against weather and animals")
    cx = cz = 3.0
    m.disc(cx, 0, cz, 3.2, "stone")
    m.disc(cx, 1, cz, 3.2, "stone_dark", ring=True)
    for y in range(2, 6):
        m.disc(cx, y, cz, 3.0, "earth_dark" if y == 4 else "earth", ring=True)
    m.disc(cx, 6, cz, 3.0, "rope", ring=True)
    for y, r in ((6, 2.2), (7, 2.9), (8, 2.0), (9, 1.0)):
        m.disc(cx, y, cz, r, "wattle")
    m.disc(cx, 7, cz, 2.9, "timber_dark", ring=True)
    m.put(3, 10, 3, "timber_dark")
    m.box(2, 2, 0, 4, 4, 0, "timber_dark")    # the hatch
    m.put(3, 3, 0, "timber_light")
    m.box(2, 1, -1, 4, 1, -1, "stone")        # its step
    return m


# --- 2. workbench -----------------------------------------------------------------------

def bench_a():
    m = Model("bench-a", "Trestle bench",
              "a plank top on two A-frame trestles with a vise, a saw and a pegboard of tools "
              "behind; assumes hand tools and local timber")
    m.box(0, 3, 0, 6, 3, 2, "timber_light")
    for x in (1, 5):
        for z in (0, 2):
            m.column(x, 0, 2, z, "timber_dark")
        m.put(x, 1, 1, "timber_dark")
    m.box(1, 1, 1, 5, 1, 1, "timber")                     # the stretcher
    m.box(0, 4, 0, 0, 4, 1, "metal")                      # the vise
    m.put(0, 3, -1, "metal")
    m.box(2, 4, 1, 4, 4, 1, "metal")                      # a saw blade on the top
    m.put(5, 4, 1, "timber_dark")
    m.box(4, 4, 2, 5, 4, 2, "timber")                     # a log being worked
    m.box(0, 4, 3, 6, 7, 3, "timber_dark")                # the pegboard
    for x, y in ((1, 6), (3, 5), (3, 6), (5, 6), (5, 5)):
        m.put(x, y, 2, "metal")
    m.put(2, 7, 2, "rope")
    return m


def bench_b():
    m = Model("bench-b", "Fabricator bench",
              "the ship's fabricator as a console with a lit print bed under a gantry, an ore "
              "hopper beside; assumes making is printed, not hand-worked")
    m.box(0, 0, 0, 4, 3, 3, "fab")
    m.box(0, 0, 0, 4, 0, 3, "fab_dark")
    m.box(1, 1, 0, 3, 2, 0, "fab_dark")                   # the front panel
    m.put(2, 2, 0, "glow_magenta")
    m.put(1, 2, 0, "glow_cyan")
    m.box(1, 4, 0, 3, 4, 2, "glow_cyan")                  # the print bed
    for x in (0, 4):
        m.column(x, 4, 7, 3, "metal")
    m.box(0, 7, 3, 4, 7, 3, "metal")
    m.box(2, 7, 1, 2, 7, 2, "metal")                      # the head's arm
    m.box(2, 6, 1, 2, 6, 1, "fab_dark")
    m.box(5, 0, 0, 6, 1, 1, "stone_dark")                 # the hopper
    m.put(5, 2, 0, "stone")
    m.put(6, 2, 1, "stone")
    return m


def bench_c():
    m = Model("bench-c", "Stone workstand",
              "a dressed stone slab on a stone pillar, a chopping stump with an axe in it and "
              "split wood beside; assumes heavy craft (knapping, splitting) outdoors")
    m.box(0, 3, 0, 4, 3, 2, "stone")
    m.box(1, 0, 0, 3, 2, 2, "stone_dark")
    m.put(1, 4, 1, "stone_dark")                          # a core being knapped
    m.put(3, 4, 0, "timber_dark")                         # a hammer
    m.put(3, 4, 1, "metal")
    m.box(6, 0, 0, 7, 2, 1, "timber")                     # the stump
    m.box(6, 2, 0, 7, 2, 1, "timber_light")
    m.put(6, 3, 0, "metal")                               # the axe, standing in it
    m.column(6, 3, 5, 1, "timber_dark")
    m.box(6, 0, 2, 7, 1, 3, "timber_light")               # split wood
    m.put(5, 0, 3, "timber_light")
    return m


# --- 3. hunter's rack -------------------------------------------------------------------
# The colonist stands on the origin face, (0, 0, 0); the sim stacks the rack's cells one
# cell behind it (z 1).

def rack_a():
    m = Model("rack-a", "Weapon rack",
              "two posts and two rails with spears leaning on it, a bow and a quiver hung; "
              "assumes the equipment is what the rack shows")
    for x in (-2, 3):
        m.column(x, 0, 8, 1, "timber_dark")
    for y in (3, 7):
        m.box(-2, y, 1, 3, y, 1, "timber")
    for x in (-1, 1, 2):                                  # spears stood against the rails
        m.column(x, 1, 8, 2, "timber_light")
        m.put(x, 9, 2, "metal")
    m.line((0, 4, 0), (0, 7, 0), "timber_dark")           # the bow
    m.put(0, 5, -1, "rope")
    m.put(0, 6, -1, "rope")
    m.box(-2, 4, 0, -2, 6, 0, "hide")                     # a quiver
    m.put(-2, 7, 0, "timber_light")
    m.box(-2, 0, 0, 3, 0, 2, "stone_dark")                # the footing
    m.clear(0, 0, 0, 1, 0, 0)                             # where the colonist stands
    return m


def rack_b():
    m = Model("rack-b", "Muster pole",
              "one tall pole with a crossarm, hide pennants, a lamp on top and spears bundled "
              "at its foot, on a stone ring; assumes the rack is chiefly a gathering place "
              "seen from far off")
    m.disc(0.0, 0, 1.0, 1.6, "stone")
    m.column(0, 0, 13, 1, "timber_dark")
    m.box(-3, 11, 1, 3, 11, 1, "timber")
    for x in (-3, 3):
        m.box(x, 8, 1, x, 10, 1, "cloth")
        m.put(x, 7, 1, "cloth_light")
    m.put(0, 14, 1, "glow_cyan")
    m.put(0, 15, 1, "fab")
    for x, z in ((1, 1), (-1, 1), (0, 2)):                # the spear bundle
        m.line((x, 0, z), (0, 6, 1), "timber_light")
    m.put(1, 7, 1, "metal")
    m.put(-1, 7, 1, "metal")
    m.put(0, 4, 1, "rope")
    m.cells.pop((0, 0, 0), None)                          # where the colonist stands
    return m


def rack_c():
    m = Model("rack-c", "Hide frame and locker",
              "a lashed frame with a stretched hide and a fabricated equipment locker beside "
              "it; assumes the rack is where kills are dressed and gear is kept")
    for x in (-3, 2):
        m.column(x, 0, 8, 2, "timber_dark")
    m.box(-3, 8, 2, 2, 8, 2, "timber_dark")
    m.box(-3, 1, 2, 2, 1, 2, "timber")
    m.box(-2, 2, 2, 1, 7, 2, "hide")
    for y in (3, 5):
        m.put(-2, y, 2, "rope")
        m.put(1, y, 2, "rope")
    m.box(-1, 3, 2, 0, 5, 2, "earth")                     # the darker hide centre
    m.box(3, 0, 1, 4, 5, 2, "fab")                        # the locker
    m.box(3, 0, 1, 3, 5, 1, "fab_dark")
    m.put(4, 3, 1, "glow_cyan")
    m.put(4, 6, 1, "metal")
    return m


# --- 4. latrine -------------------------------------------------------------------------
# The pit is the origin face; the colonist stands over it at (0, 0, 0).

def latrine_a():
    m = Model("latrine-a", "Wattle screen",
              "a woven-branch screen on three sides of the pit, open in front, a plank rim "
              "over the pit and an earth heap with a scoop; assumes privacy, not shelter")
    for x in range(-2, 3):
        for y in range(0, 7):
            m.put(x, y, 2, "wattle" if (x + y) % 2 else "timber_dark")
    for x in (-2, 2):
        for z in range(-1, 2):
            for y in range(0, 7):
                m.put(x, y, z, "wattle" if (z + y) % 2 else "timber_dark")
        m.column(x, 0, 7, -1, "timber_dark")
        m.column(x, 0, 7, 2, "timber_dark")
    m.box(-1, 0, -1, 1, 0, 1, "timber")
    m.clear(0, 0, 0, 0, 0, 0)                             # the pit
    m.box(3, 0, 0, 4, 0, 1, "earth_dark")                 # the cover earth
    m.put(3, 1, 1, "earth_dark")
    m.line((4, 1, 0), (4, 3, 0), "timber_light")          # the scoop
    return m


def latrine_b():
    m = Model("latrine-b", "Plank booth",
              "a closed timber booth over the pit with a roof, a door left ajar and a small "
              "warm lamp; assumes shelter from rain and a door")
    for x in range(-2, 3):
        for z in range(-2, 3):
            if x in (-2, 2) or z in (-2, 2):
                for y in range(0, 9):
                    m.put(x, y, z, "timber" if y % 2 else "timber_light")
    for x in (-2, 2):
        for z in (-2, 2):
            m.column(x, 0, 9, z, "timber_dark")
    m.clear(-1, 0, -2, 1, 6, -2)                          # the doorway
    m.box(-1, 0, -3, -1, 6, -3, "timber_dark")            # the door, swung out
    m.box(-1, 0, -4, -1, 6, -4, "timber_dark")
    m.put(-1, 5, -3, "timber")
    for z in range(-3, 4):                                # the roof
        y = 10 - (1 if z > 0 else 0)
        for x in range(-3, 4):
            m.put(x, y, z, "timber_dark")
    m.put(0, 8, -3, "glow_warm")
    m.put(0, 7, 2, "fab_dark")                            # a vent
    m.box(-1, 0, 1, 1, 1, 1, "timber")                    # the seat box at the back
    return m


def latrine_c():
    m = Model("latrine-c", "Cloth screen",
              "a curved screen of ship's fabric on light poles round the pit and a fabricated "
              "lid; assumes fabric from the ship and a portable latrine")
    import math
    for a in range(0, 360, 5):
        r = math.radians(a)
        x, z = round(2.6 * math.cos(r)), round(2.6 * math.sin(r))
        if z < 0 and abs(x) < 2:
            continue                                      # open at the front
        for y in range(1, 7):
            m.put(x, y, z, "cloth_light" if y <= 2 else "cloth")
    for x, z in ((-3, -1), (3, -1), (-2, 2), (2, 2), (0, 3)):
        m.column(x, 0, 7, z, "metal")
    m.put(0, 8, 3, "glow_magenta")                        # the occupied light
    m.box(1, 0, 0, 1, 0, 1, "fab")                        # the lid, folded back
    m.put(1, 1, 1, "fab")
    return m


# --- 5. beacon --------------------------------------------------------------------------
# The drone sets it down; (0, 0, 0) is its foot. Its job light (cyan here) is the slot a job
# colour would take.

def beacon_a():
    m = Model("beacon-a", "Survey stake",
              "a thin fabricated stake with ground fins and a lit head; assumes a beacon is "
              "driven into the ground and reads as a point")
    for x, z in ((-1, 0), (1, 0), (0, -1), (0, 1)):
        m.put(x, 0, z, "fab_dark")
    m.column(0, 0, 5, 0, "fab")
    m.put(0, 3, 0, "glow_magenta")
    m.box(0, 6, 0, 0, 7, 0, "glow_cyan")
    m.put(0, 8, 0, "fab_dark")
    return m


def beacon_b():
    m = Model("beacon-b", "Tripod pod",
              "a small pod on three splayed legs with a lit ring and an aerial; assumes a "
              "beacon is a device that stands on any ground")
    for foot in ((-2, 0, -1), (2, 0, -1), (0, 0, 2)):
        m.line(foot, (0, 3, 0), "metal")
    m.box(-1, 3, -1, 1, 4, 1, "fab")
    m.disc(0, 5, 0, 1.0, "glow_cyan", ring=True)
    m.put(0, 5, 0, "fab_dark")
    m.column(0, 6, 8, 0, "metal")
    m.put(0, 9, 0, "glow_magenta")
    return m


def beacon_c():
    m = Model("beacon-c", "Ground disc and beam",
              "a flat disc laid on the ground with a lit rim and a short light column; "
              "assumes a beacon marks an area more than a point")
    m.disc(0, 0, 0, 2.5, "fab_dark")
    m.disc(0, 0, 0, 2.5, "glow_cyan", ring=True)
    m.box(0, 1, 0, 0, 2, 0, "fab")
    m.column(0, 3, 6, 0, "glow_violet")
    return m


# --- 6. designation markers -------------------------------------------------------------
# Each family: dig here, fell this, gather here. (0, 0, 0) is the marked face's air cell.

def marks_a():
    out = []
    dig = Model("marks-a-dig", "Flag stakes: dig", "square amber flag")
    fell = Model("marks-a-fell", "Flag stakes: fell", "magenta pennant")
    gather = Model("marks-a-gather", "Flag stakes: gather", "cyan swallowtail")
    for m in (dig, fell, gather):
        m.column(0, 0, 4, 0, "timber_light")
    dig.box(1, 3, 0, 2, 4, 0, "glow_warm")
    fell.box(1, 3, 0, 1, 4, 0, "glow_magenta")
    fell.put(2, 4, 0, "glow_magenta")
    gather.box(1, 3, 0, 1, 4, 0, "glow_cyan")
    gather.put(2, 4, 0, "glow_cyan")
    gather.put(2, 2, 0, "glow_cyan")
    gather.put(1, 2, 0, "glow_cyan")
    for m in (dig, fell, gather):
        m.idea = ("small stakes with a cloth flag whose shape and colour name the job; assumes "
                  "a drone or colonist plants a physical flag")
        out.append(m)
    return out


def marks_b():
    dig = Model("marks-b-dig", "Light brackets: dig", "")
    fell = Model("marks-b-fell", "Light brackets: fell", "")
    gather = Model("marks-b-gather", "Light brackets: gather", "")
    # dig: four corner brackets round a 4 x 4 patch
    for (cx, cz, sx, sz) in ((-2, -2, 1, 1), (3, -2, -1, 1), (-2, 3, 1, -1), (3, 3, -1, -1)):
        dig.put(cx, 0, cz, "glow_warm")
        dig.put(cx + sx, 0, cz, "glow_warm")
        dig.put(cx, 0, cz + sz, "glow_warm")
    # fell: a ring round the trunk with four ticks out
    fell.disc(0, 0, 0, 2.0, "glow_magenta", ring=True)
    for x, z in ((0, -3), (0, 3), (-3, 0), (3, 0)):
        fell.put(x, 0, z, "glow_magenta")
    # gather: a dotted ring and a centre dot
    gather.disc(0, 0, 0, 2.0, "glow_cyan", ring=True)
    for k in list(gather.cells):
        if (k[0] + k[2]) % 2:
            del gather.cells[k]
    gather.put(0, 0, 0, "glow_cyan")
    out = []
    for m in (dig, fell, gather):
        m.idea = ("flat glowing brackets and rings laid on the ground round the target, the AI's "
                  "own marks; assumes marks are light, not objects")
        out.append(m)
    return out


def marks_c():
    dig = Model("marks-c-dig", "Tokens: dig", "")
    fell = Model("marks-c-fell", "Tokens: fell", "")
    gather = Model("marks-c-gather", "Tokens: gather", "")
    # dig: a little stone cairn with an earth-coloured cap stone
    dig.box(-1, 0, -1, 1, 0, 1, "stone")
    dig.box(-1, 1, 0, 0, 1, 0, "stone_dark")
    dig.put(0, 1, -1, "stone_dark")
    dig.put(0, 2, 0, "earth")
    # fell: a short post with a cloth band tied round it
    fell.column(0, 0, 3, 0, "timber_dark")
    fell.put(0, 2, 0, "cloth")
    fell.put(1, 2, 0, "cloth")
    fell.put(1, 1, 0, "cloth")
    # gather: an empty woven basket
    gather.disc(0, 0, 0, 1.0, "wattle")
    gather.disc(0, 1, 0, 1.0, "wattle", ring=True)
    gather.disc(0, 2, 0, 1.0, "rope", ring=True)
    out = []
    for m in (dig, fell, gather):
        m.idea = ("small physical things a colonist would leave: a cairn, a tied band, a basket; "
                  "assumes marks are objects in the world, no light")
        out.append(m)
    return out


SUBJECTS = [
    ("store", "Store", [store_a, store_b, store_c]),
    ("bench", "Workbench", [bench_a, bench_b, bench_c]),
    ("rack", "Hunter's rack", [rack_a, rack_b, rack_c]),
    ("latrine", "Latrine", [latrine_a, latrine_b, latrine_c]),
    ("beacon", "Beacon", [beacon_a, beacon_b, beacon_c]),
    ("marks", "Designation markers", [marks_a, marks_b, marks_c]),
]


def all_models():
    """Every candidate, by subject and letter: [(subject, letter, [Model, ...])]."""
    out = []
    for key, _, makers in SUBJECTS:
        for letter, make in zip("abc", makers):
            made = make()
            out.append((key, letter, made if isinstance(made, list) else [made]))
    return out
