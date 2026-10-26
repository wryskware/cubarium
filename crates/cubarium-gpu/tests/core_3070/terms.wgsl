// One invocation per workgroup, so the original workgroup accesses are race free.
var<workgroup> wgTerms: array<RcTerms, 8>;
var<workgroup> wgTF: array<vec4<f32>, 4>;
var<workgroup> wgTD: array<vec4<f32>, 4>;
fn tagged(x: f32) -> RcTerms {
 var t: RcTerms;
 t.ratio = vec3(x, x + 1.0, x + 2.0); t.refl = vec3(x + 3.0, x + 4.0, x + 5.0);
 t.f = x + 6.0; t.ring = x + 7.0; t.foam = x + 8.0; t.glint = x + 9.0;
 t.hz = x + 10.0; t.streak = x + 11.0; t.mo = vec3(x + 12.0, x + 13.0, x + 14.0);
 t.mn = vec3(x + 15.0, x + 16.0, x + 17.0); t.mclamp = x + 18.0;
 t.mdepth = x + 19.0; t.film = x + 20.0; return t;
}
fn exercise() {
 for (var i = 0u; i < 8u; i++) { wgTerms[i] = tagged(100.0 + f32(i) * 32.0); }
 for (var i = 0u; i < 4u; i++) { wgTF[i] = vec4(1.0, 2.0, 3.0, 4.0) + f32(i) * 10.0; wgTD[i] = vec4(21.0, 22.0, 23.0, 24.0) + f32(i) * 10.0; }
 let g = i32(CASE % 4u); let own = (CASE / 4u) % 16u;
 let slots = ((CASE / 64u) % 8u) * 0x01010101u;
 terms(mwTermsOf(g, tagged(0.0), tagged(32.0), tagged(64.0), tagged(96.0), own, slots, (CASE / 512u) % 4u));
}
