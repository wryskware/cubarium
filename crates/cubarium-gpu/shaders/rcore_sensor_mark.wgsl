// SENSOR stage 2: whether the drone sensor view's patch covers scene pixel `p` this frame, for
// the temporal resolves' inputs (`temporal.wgsl`, `fsr_game.wgsl`), which declare the record
// read-only as `sensorMark` (a 16-byte placeholder while the sensor is off: nothing marked).
// The patch is drawn over the jittered frame in screen space, round an animal the surface's
// depth does not hold, so its pixels may not trust history reprojected by that depth: FSR
// takes them as reactive, the game's resolve takes their sample alone. Composed after
// `rcore_sensor_layout.wgsl`.
fn sensorMarked(p: vec2<i32>) -> bool {
    var marked = false;
    if (arrayLength(&sensorMark) > SENSOR_HEAD && sensorMark[SENSOR_DRAWN] != 0u) {
        let lo = vec2<i32>(i32(sensorMark[SENSOR_UNION]), i32(sensorMark[SENSOR_UNION + 1u]));
        let hi = vec2<i32>(i32(sensorMark[SENSOR_UNION + 2u]), i32(sensorMark[SENSOR_UNION + 3u]));
        if (all(p >= lo) && all(p < hi)) {
            let n = min(sensorMark[SENSOR_RECTS], SENSOR_MOST_RECTS);
            let info = SENSOR_HEAD + sensorMark[SENSOR_CAP_PX];
            for (var k = 0u; k < n; k++) {
                let r = SENSOR_RECT + SENSOR_RECT_WORDS * k;
                let q = p - vec2<i32>(i32(sensorMark[r]), i32(sensorMark[r + 1u]));
                let size = vec2<i32>(i32(sensorMark[r + 2u]), i32(sensorMark[r + 3u]));
                if (all(q >= vec2(0)) && all(q < size)) {
                    let i = sensorMark[r + 4u] + u32(q.y) * u32(size.x) + u32(q.x);
                    marked = (sensorMark[info + i] & SENSOR_MARK_BIT) != 0u;
                }
            }
        }
    }
    return marked;
}
