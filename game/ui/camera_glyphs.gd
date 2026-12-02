extends RefCounted
## CAM-ANCHOR (Wrysk 2026-12-02, mock-up C: "the pointer becomes an orbit/zoom glyph at the
## anchor while the gesture runs"; a trial, its look Wrysk's): the free camera's two anchor
## glyphs, one source each, drawn as SVG at any size. The world view draws the orbit glyph at
## an orbit drag's press point and shows the zoom glyph as the pointer while a wheel zoom runs.
## Both are the theme's warm (WarningText's colour, design language "warm" #FDA243) inside a
## thin outline of its near-black backing (NeonMark's `backing`, opaque), so they read on sand,
## water and night. The centre dot is the anchor: each image's hotspot is its middle.

## The glyph's side at the 1920×1080 design size, pixels (scaled with the UI).
const SIZE_PX := 28.0
const THEME := "res://ui/neon/neon_theme.tres"
## The SVGs' own square (viewBox), centred on (16, 16).
const BOX := 32.0
const C := 16.0


## The warm accent and the outline colour, read from the theme.
static func colours() -> Array[Color]:
	var theme := load(THEME) as Theme
	var warm := Color("#FDA243")
	var dark := Color("#050314")
	if theme != null:
		if theme.has_color(&"font_color", &"WarningText"):
			warm = theme.get_color(&"font_color", &"WarningText")
		if theme.has_color(&"backing", &"NeonMark"):
			dark = theme.get_color(&"backing", &"NeonMark")
	dark.a = 1.0
	return [warm, dark]


## Orbit: two curved arrows round a small centre dot, one over the top turning right, one
## under the bottom turning left.
static func orbit_svg(warm: Color, dark: Color) -> String:
	var r := 10.0
	var parts: Array = []
	for half in [0, 1]:
		var a0 := deg_to_rad(205.0 + 180.0 * half)
		var a1 := deg_to_rad(322.0 + 180.0 * half)
		var p0 := _on(r, a0)
		var p1 := _on(r, a1)
		var arc := "M%.2f %.2f A%.2f %.2f 0 0 1 %.2f %.2f" % [p0.x, p0.y, r, r, p1.x, p1.y]
		# The head: its tip a little on past the arc's end, along the turn.
		var tangent := Vector2(-sin(a1), cos(a1))
		var normal := Vector2(cos(a1), sin(a1))
		var tip := p1 + tangent * 4.2
		var head := [tip, p1 + normal * 3.4 - tangent * 0.4, p1 - normal * 3.4 - tangent * 0.4]
		parts.append([arc, head])
	return _svg(parts, warm, dark)


## Zoom: a small centre dot with four short arrows pointing out along the diagonals.
static func zoom_svg(warm: Color, dark: Color) -> String:
	var parts: Array = []
	for i in 4:
		var d := Vector2.from_angle(deg_to_rad(45.0 + 90.0 * i))
		var n := Vector2(-d.y, d.x)
		var a := Vector2(C, C) + d * 5.5
		var b := Vector2(C, C) + d * 9.5
		var line := "M%.2f %.2f L%.2f %.2f" % [a.x, a.y, b.x, b.y]
		var tip := Vector2(C, C) + d * 13.6
		var head := [tip, b + n * 3.2 - d * 0.6, b - n * 3.2 - d * 0.6]
		parts.append([line, head])
	return _svg(parts, warm, dark)


## The glyph `kind` ("orbit" or "zoom") as an image `px` pixels square.
static func image(kind: String, px: int) -> Image:
	var c := colours()
	var svg := orbit_svg(c[0], c[1]) if kind == "orbit" else zoom_svg(c[0], c[1])
	var img := Image.new()
	var err := img.load_svg_from_string(svg, float(maxi(px, 8)) / BOX)
	if err != OK:
		push_warning("camera_glyphs: the %s glyph did not draw (%s)" % [kind, error_string(err)])
		img = Image.create(maxi(px, 8), maxi(px, 8), false, Image.FORMAT_RGBA8)
	return img


## The glyph's side in screen pixels for a canvas drawn at `ui_scale` (1 at the design size).
static func side_px(ui_scale: float) -> int:
	return maxi(8, roundi(SIZE_PX * ui_scale))


static func _on(r: float, a: float) -> Vector2:
	return Vector2(C + r * cos(a), C + r * sin(a))


## Every stroke and head twice: first wide in the dark (the outline), then the warm over it.
static func _svg(parts: Array, warm: Color, dark: Color) -> String:
	var w := "#" + warm.to_html(false)
	var k := "#" + dark.to_html(false)
	var under := ""
	var over := ""
	for part in parts:
		var pts := " ".join(part[1].map(func(p: Vector2): return "%.2f,%.2f" % [p.x, p.y]))
		under += '<path d="%s" fill="none" stroke="%s" stroke-width="5" stroke-linecap="round"/>' % [part[0], k]
		under += '<polygon points="%s" fill="%s" stroke="%s" stroke-width="3" stroke-linejoin="round"/>' % [pts, k, k]
		over += '<path d="%s" fill="none" stroke="%s" stroke-width="2.2" stroke-linecap="round"/>' % [part[0], w]
		over += '<polygon points="%s" fill="%s"/>' % [pts, w]
	under += '<circle cx="%.1f" cy="%.1f" r="3.6" fill="%s"/>' % [C, C, k]
	over += '<circle cx="%.1f" cy="%.1f" r="2.3" fill="%s"/>' % [C, C, w]
	return '<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" viewBox="0 0 %d %d">%s%s</svg>' \
		% [int(BOX), int(BOX), int(BOX), int(BOX), under, over]
