// SENSOR stage 2: the drone sensor view's record, laid out in words (`render_core/sensor.rs`
// mirrors these; its test `the_wgsl_layout_matches` checks they agree). Composed first into
// every module that reads it: the animal passes' record (`rcore_sensor_record.wgsl`), the
// sensor's own passes (`rcore_sensor.wgsl`) and the two temporal resolves' input passes
// (`rcore_sensor_mark.wgsl`).
//
// Everything lives in rects of the picture round the chosen animals (the CPU projects each
// animal's bounding spheres, grows the box by the patch's furthest reach, aligns it to the
// distance's cells and merges rects that meet; at most 16, disjoint). A rect's pixels and
// cells are stored row by row at its own base in the record's two planes and in the atlas
// buffer; passes are dispatched over the rects' 8 x 8 tiles alone.
//
// The head:
// - 0 armed (this frame: the planes are cleared and written; `sensorArm`), 1 active (last
//   frame's boxes found a slot hidden or easing; kept), 2 drawn (this frame drew patches);
// - 3..15 from the CPU each frame: the rects, the pixel and cell tiles, the cell (pixels), the
//   ease's step (f32), the rects' union (x0, y0, x1, y1, exclusive), the planes' capacity in
//   pixels and in cells, a bit a slot whose animal is still chosen (one no longer chosen
//   keeps its slot while its patch eases out, as if it were seen), and a bit a slot whose
//   fragments the terrain hides are recorded too (`[sensor] through_ground`, its animal not
//   under a roof of terrain; 0 while the switch is off);
// - 16 each slot's ease (f32, 0..1; kept across frames, set to 0 by the CPU when the slot
//   takes another animal or comes back on screen), 32 each slot's reach this frame (f32, 0
//   none), 48 each slot's box (65535 less first x and y, last x and y plus one; atomic max),
//   112 each slot's hidden fragments, 128 hidden pixels, 144.. the composite's counts and
//   the hidden fragments of animals not chosen (dropped);
// - 160 the chosen figures (a count, then (figure number, slot) pairs; the CPU's);
// - 232 the rects (8 words each: screen x, y, width, height; pixel base, cell base; first
//   pixel tile, first cell tile; the CPU's);
// - 360 the patches this frame (`sensorBoxes`: a count, then 8 words each);
// - from SENSOR_HEAD: a word a rect pixel, the nearest kept fragment's view depth (bits
//   inverted, atomic max: 0 none); then a word a rect pixel, that fragment's unlit colour (7
//   bits a channel, square root, bits 0-20), its face's axis (bits 21-22), whether the plants
//   hid it (bit 23), its slot (bits 24-29), and whether the patch covers the pixel this frame
//   (bit 30, the resolves' mark).
const SENSOR_SLOTS = 16u;
const SENSOR_NONE = 63u;
const SENSOR_ARMED = 0u;
const SENSOR_ACTIVE = 1u;
const SENSOR_DRAWN = 2u;
const SENSOR_RECTS = 3u;
const SENSOR_PX_TILES = 4u;
const SENSOR_CELL_TILES = 5u;
const SENSOR_CELL = 6u;
const SENSOR_STEP = 7u;
const SENSOR_UNION = 8u;
const SENSOR_CAP_PX = 12u;
const SENSOR_CAP_CELLS = 13u;
const SENSOR_WANTED = 14u;
const SENSOR_GROUND = 15u;
const SENSOR_EASE = 16u;
const SENSOR_REACH = 32u;
const SENSOR_BOXES = 48u;
const SENSOR_HIDDEN_FRAGMENTS = 112u;
const SENSOR_HIDDEN_PIXELS = 128u;
const SENSOR_COUNT_PATCH = 144u;
const SENSOR_COUNT_HIDDEN = 145u;
const SENSOR_COUNT_VISIBLE = 146u;
const SENSOR_COUNT_UNCHOSEN = 147u;
const SENSOR_MAP = 160u;
const SENSOR_MAP_PAIRS = 32u;
const SENSOR_RECT = 232u;
const SENSOR_RECT_WORDS = 8u;
const SENSOR_MOST_RECTS = 16u;
const SENSOR_PATCHES = 360u;
const SENSOR_HEAD = 512u;
const SENSOR_MARK_BIT = 0x40000000u;
// A tiled dispatch's workgroups along x (more go on along y).
const SENSOR_TILE_ROW = 32768u;
