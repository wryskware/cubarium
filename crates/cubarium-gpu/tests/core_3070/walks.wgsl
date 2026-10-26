var<private> emitCells: array<vec4<u32>, 16>;
fn exercise() {
 let c = vec3(i32(CASE % 5u) - 1, i32((CASE / 5u) % 12u) - 2, i32((CASE / 60u) % 12u) - 2);
 let o = vec3<f32>(c) + vec3(0.5);
 let axis = (CASE / 720u) % 6u;
 var d = vec3(0.0); d[axis % 3u] = select(-1.0, 1.0, axis < 3u);
 if ((CASE & 4096u) != 0u) { d = normalize(vec3(1.0, -1.0, 1.0)); }
 let st = vec3<i32>(sign(d)); var start: Cursor; start.c = c; start.axis = i32(axis % 3u);
 let cap = array<f32, 4>(-1.0, 0.0, 0.5, 12.0)[(CASE / 31u) % 4u];
 let h = rcFirst(o, d, rcRcp(d), st, start, cap, BIT_SOLID | BIT_DRAWN);
 vi(h.c); word(u32(h.axis)); fi(h.t); vu(h.v); word(u32(h.found));
 u.sunK = vec4(d, 0.0);
 fi(rcSun(o, c)); fi(mrPlantSun(o, c, d, cap)); fi(mrRun(o, d, c, 0.0, cap));
 word(u32(rcSkyRay(o, d))); fi(surfaceNear(c.x, max(c.y, 0), c.z));
 fi(rcColumnSurface(c.x, c.y, c.z, 37.25));
 // Probe a nonzero base, collision chains, empty termination and a full table.
 let key = u32((wrapZ(3) * H + 2) * W + wrapX(1)) + 1u;
 let hash = ((key * 0x9E3779B1u) >> 29u) & 7u;
 u.view = vec4(0, 0, 4, select(8, 0, CASE % 7u == 0u));
 for (var j = 0u; j < 8u; j++) { emitCells[4u + j] = vec4(key + 1u); }
 let slot = (hash + CASE % 8u) & 7u;
 if (CASE % 3u == 0u) { emitCells[4u + slot].x = key; }
 if (CASE % 3u == 1u) { emitCells[4u + slot].x = 0u; }
 word(u32(cellEntry(1, 2, 3)));
 effects();
}
