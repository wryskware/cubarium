const MW_TABLE = 8u; const MW_FLOOR_NONE = 10u; const MW_FLOOR_SKY = 9u;
var<workgroup> tbTag: array<atomic<u32>, 16>;
var<workgroup> tbOwner: array<atomic<u32>, 16>;
var<workgroup> tbLo: array<atomic<u32>, 16>;
var<workgroup> tbHi: array<atomic<u32>, 16>;
var<private> msKeys: array<vec2<u32>, 9>;
fn testVis(p: vec2<i32>, s: i32) -> vec4<u32> { return vec4(1u, 2u, 3u, select(0u, 1u, (CASE & 1u) != 0u)); }
fn mwFloorKey(v: vec4<u32>) -> vec2<u32> { return vec2(42u, 43u); }
fn mwKeyIs(a: vec2<u32>, b: vec2<u32>) -> bool { return all(a == b); }
fn exercise() {
 let key = vec2(7u, 11u); let hash = max(tbHash(key, 0x632BE5ABu), 1u);
 let start = hash % MW_TABLE; let base = select(0u, 8u, (CASE & 2u) != 0u);
 let mode = (CASE / 4u) % 4u; let offset = (CASE / 16u) % 8u;
 for (var j = 0u; j < 16u; j++) {
   atomicStore(&tbTag[j], hash + 1u); atomicStore(&tbOwner[j], 17u);
   atomicStore(&tbLo[j], 19u); atomicStore(&tbHi[j], 23u);
 }
 let entry = base + (start + offset) % MW_TABLE;
 if (mode == 0u) { atomicStore(&tbTag[entry], 0u); }
 if (mode == 1u) { atomicStore(&tbTag[entry], hash); }
 if (mode == 3u) { for (var j = 0u; j < 8u; j++) { atomicStore(&tbTag[base + j], 0u); } }
 word(tbAsk(base, key, CASE % 31u));
 // Include ALL side effects, even the other table's sentinels on saturation.
 for (var j = 0u; j < 16u; j++) {
  word(atomicLoad(&tbTag[j])); word(atomicLoad(&tbOwner[j])); word(atomicLoad(&tbLo[j])); word(atomicLoad(&tbHi[j]));
 }
 for (var j = 0u; j < 9u; j++) { msKeys[j] = vec2(0u); }
 let neighbor = (CASE / 128u) % 10u;
 if (neighbor < 9u) { msKeys[neighbor] = vec2(42u, 43u); }
 // Two matching neighbors distinguish "first" from accidental fall-through.
 if (neighbor < 8u && (CASE & 4u) != 0u) { msKeys[neighbor + 1u] = vec2(42u, 43u); }
 let p = vec2(i32((CASE / 1280u) % 3u), i32((CASE / 3840u) % 3u));
 word(mwFloorCode(p, vec2(3), 0));
}
