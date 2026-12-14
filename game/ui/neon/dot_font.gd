extends RefCounted
## DOT-FONT (Wrysk 2026-12-13): which dot font the neon UI's six Gridlite roles
## (ui/neon/fonts/*.tres) draw with. "gridlite" is Gridlite PE, today's look and the default.
## "ours" is our own dot font, a trial: its glyph table is design/ui/dot-font/hand/glyphs.txt
## and `scripts/install-dot-font.sh` builds it into fonts/cubarium-dots.ttf (not committed,
## like every font file). It has Gridlite's lattice, metrics and four axes, so the roles'
## settings, `Gridlite`'s readings and NeonDotField's unlit dots hold for it as they are.
##
## The switch changes the roles' `base_font` in place. Every scene shares those cached
## resources, so labels already on screen redraw in the other font. Our file is read again
## when it has changed on disk: rebuild it, go to Gridlite and back, and the new glyphs show.
## Where our file is missing the roles stay on Gridlite.
##
## No class_name: a script that uses this preloads it (`const DotFont := preload(...)`), so it
## works in a run that started before Godot's editor has listed a new global class.

const OURS_PATH := "res://fonts/cubarium-dots.ttf"
const ROLES := ["title", "chrome", "chrome_keycap", "chrome_negative", "chrome_pressed", "chrome_secondary"]

## The font in force: "gridlite" or "ours".
static var in_force := "gridlite"

## Held so these stay the cached resources every later load returns.
static var _roles: Array[FontVariation] = []
static var _gridlite: Font
static var _ours: FontFile
static var _ours_stamp := -1
static var _ours_path := ""


## Whether our font's file is there to switch to.
static func available(path := OURS_PATH) -> bool:
	return FileAccess.file_exists(path)


## Put the roles on `which` ("gridlite" or "ours"). Returns the font now in force: "gridlite"
## when ours was asked for and its file is missing or can't be read.
static func use(which: String, path := OURS_PATH) -> String:
	if _roles.is_empty():
		for r in ROLES:
			var fv: FontVariation = load("res://ui/neon/fonts/%s.tres" % r)
			if fv != null:
				_roles.append(fv)
		if not _roles.is_empty():
			_gridlite = _roles[0].base_font
	var font := _gridlite
	in_force = "gridlite"
	if which == "ours":
		var ours := _load_ours(path)
		if ours != null:
			font = ours
			in_force = "ours"
	var changed := false
	for fv in _roles:
		if fv.base_font != font:
			fv.base_font = font
			changed = true
	if changed:
		# the roles keep their ids, so the dot fields' kept shapings hold the other font's glyphs
		NeonDotField.forget_shapes()
	return in_force


static func _load_ours(path: String) -> FontFile:
	if not FileAccess.file_exists(path):
		return null
	var stamp := int(FileAccess.get_modified_time(path))
	if _ours != null and _ours_path == path and _ours_stamp == stamp:
		return _ours
	var ff := FontFile.new()
	if ff.load_dynamic_font(path) != OK:
		push_warning("DotFont: can't read %s" % path)
		return null
	# Gridlite's import settings (fonts/gridlite-pe-vf-all.ttf.import)
	ff.antialiasing = TextServer.FONT_ANTIALIASING_GRAY
	ff.hinting = TextServer.HINTING_LIGHT
	ff.subpixel_positioning = TextServer.SUBPIXEL_POSITIONING_DISABLED
	ff.generate_mipmaps = false
	ff.multichannel_signed_distance_field = false
	ff.disable_embedded_bitmaps = true
	ff.keep_rounding_remainders = true
	ff.allow_system_fallback = true
	_ours = ff
	_ours_path = path
	_ours_stamp = stamp
	return ff
