fn exercise() {
 // Particle-depth segments too: zero/reversed, horizontal threshold either side,
 // starts on either side of the band, wholly above/below, and both crossings.
 let intervals = array<vec2<f32>, 7>(vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.00001),
     vec2(0.0, 1.0), vec2(0.0, 8.0), vec2(1.0, 8.0), vec2(-1.0, 2.0));
 let ys = array<f32, 9>(-1.0, -0.000010001, -0.00001, -0.000009999, -0.0,
     0.000009999, 0.00001, 0.000010001, 1.0);
 let ab = intervals[CASE % 7u]; let dy = ys[(CASE / 7u) % 9u];
 let height = array<f32, 5>(-1.0, 0.0, 0.5, 1.0, 5.0)[(CASE / 63u) % 5u];
 u.fogK.w = array<f32, 4>(-1.0, 0.0, 0.001, 2.0)[(CASE / 315u) % 4u];
 let s = skFogSpan(vec3(0.0, height, 0.0), vec3(1.0, dy, 0.0), ab.x, ab.y, 0.5);
 fi(s.entry); fi(s.band); fi(s.above);
}
