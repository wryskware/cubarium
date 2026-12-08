extends SceneTree
## SAVE-BACKDROP-TESTS: an independent pass on the save's own picture (backdrop.webp) behind the
## loading screen and the title's Continue, written from the requirement, not from the code:
##   godot --headless --path game --script res://tests/save_backdrop_indep_test.gd
## (Wrysk, 2026-12-07, design/direction.md "The save's own picture behind loading and Continue".)
## It aims at what save_backdrop_test.gd does not try:
## - same frame: the backdrop is the frame the thumbnail was taken from, even when the view has
##   shown newer frames by the time the save's files are written (a manual save commits only
##   once the session says it saved);
## - the shell's autosave picture refresh, end to end: thumbnail and backdrop agree, the width
##   and quality come from shell.cfg [saves];
## - never scaled up: a framed view whose frame is smaller than the screen;
## - fallback: a damaged or empty backdrop.webp shows the thumbnail, not the stand-in;
## - stale pictures: a decode overtaken by another save's (or by no save) is never shown, and a
##   slot saved again shows its new picture, not the cached old one;
## - the loading screen opened by name through the shell shows that save's picture, and a
##   running world still shows through.
## Prints PASS/FAIL lines; exits 0 only if all passed.

const MAIN := preload("res://main.tscn")
const SaveFiles := preload("res://ui/save_files.gd")
const View := preload("res://world/world_view.gd")

## The frames a decode or a files-thread job may take before a check gives up (bounded waits).
const LIMIT := 300

var failures := 0


func _initialize() -> void:
	run.call_deferred()


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func until(ready: Callable, limit: int = LIMIT) -> bool:
	for i in limit:
		if ready.call():
			return true
		await process_frame
	return ready.call()


func run() -> void:
	var temp := "/tmp/cubarium-save-backdrop-indep-%d" % Time.get_ticks_usec()
	DirAccess.make_dir_recursive_absolute(temp)
	await test_same_frame()
	await test_small_frame_not_upscaled()
	await test_autosave_refresh(temp.path_join("refresh"))
	await test_damaged_backdrop(temp.path_join("damaged"))
	await test_overtaken_decode(temp.path_join("overtaken"))
	await test_saved_again(temp.path_join("again"))
	await test_loading_by_name(temp.path_join("loading"))
	SaveFiles.remove_tree(temp)
	print("SAVE BACKDROP INDEP TEST: %d failures" % failures)
	quit(1 if failures > 0 else 0)


# --- fixtures ---------------------------------------------------------------------------------

## A renderer that hands the view whatever frame it is given (the CPU path: no shared slot).
class FrameFeed:
	extends RefCounted
	var frame = null
	func take_frame():
		return frame
	func set_camera(_zoom: float, _center: Vector2, _screen: Vector2i) -> void:
		pass
	func detach() -> void:
		pass
	func free_reset() -> void:
		pass
	func free_follow(_id: int) -> void:
		pass
	func release() -> void:
		pass


## A frame as the renderer hands it: `image`'s bytes, framed (not the free camera).
static func frame_of(image: Image, generation := 1) -> Dictionary:
	var img := image.duplicate()
	img.convert(Image.FORMAT_RGBA8)
	return {"width": img.get_width(), "height": img.get_height(), "rgba": img.get_data(),
		"generation": generation, "tick": 0, "view_x": 0, "lighting_ready": true}


static func solid(w: int, h: int, c: Color) -> Image:
	var img := Image.create_empty(w, h, false, Image.FORMAT_RGBA8)
	img.fill(c)
	return img


## Four quadrants: red top left, green top right, blue bottom left, yellow bottom right.
static func quadrants(w: int, h: int) -> Image:
	var img := solid(w, h, Color.RED)
	img.fill_rect(Rect2i(w / 2, 0, w - w / 2, h / 2), Color.GREEN)
	img.fill_rect(Rect2i(0, h / 2, w / 2, h - h / 2), Color.BLUE)
	img.fill_rect(Rect2i(w / 2, h / 2, w - w / 2, h - h / 2), Color.YELLOW)
	return img


## Which of the quadrant colours `c` is ("" for none of them: black bars, or unclear).
static func hue(c: Color) -> String:
	if c.r > 0.6 and c.g > 0.6 and c.b < 0.4:
		return "yellow"
	if c.r > 0.6 and c.g < 0.4 and c.b < 0.4:
		return "red"
	if c.g > 0.6 and c.r < 0.4 and c.b < 0.4:
		return "green"
	if c.b > 0.6 and c.r < 0.4 and c.g < 0.4:
		return "blue"
	return ""


## The colours at the quarter points of `img`'s picture area (`fit` inside, at `origin`).
static func quarter_hues(img: Image, origin := Vector2i.ZERO, fit := Vector2i.ZERO) -> Array:
	if fit == Vector2i.ZERO:
		fit = img.get_size()
	var out := []
	for p in [Vector2(0.25, 0.25), Vector2(0.75, 0.25), Vector2(0.25, 0.75), Vector2(0.75, 0.75)]:
		var at := origin + Vector2i(int(p.x * fit.x), int(p.y * fit.y))
		out.append(hue(img.get_pixelv(at)))
	return out


## The non-black area of a black-barred thumbnail: [origin, size].
static func content_of(img: Image) -> Array:
	var lo := Vector2i(img.get_width(), img.get_height())
	var hi := Vector2i(-1, -1)
	for y in img.get_height():
		for x in img.get_width():
			var c := img.get_pixel(x, y)
			if c.r + c.g + c.b > 0.3:
				lo = Vector2i(mini(lo.x, x), mini(lo.y, y))
				hi = Vector2i(maxi(hi.x, x), maxi(hi.y, y))
	if hi.x < 0:
		return [Vector2i.ZERO, img.get_size()]
	return [lo, hi - lo + Vector2i.ONE]


static func decode_webp(bytes: PackedByteArray) -> Image:
	var img := Image.new()
	return img if not bytes.is_empty() and img.load_webp_from_buffer(bytes) == OK else null


## A picture file of `size` in `dir`: `name` ends .webp (lossless) or .png.
static func picture(dir: String, name: String, size: Vector2i, c: Color) -> String:
	DirAccess.make_dir_recursive_absolute(dir)
	var img := Image.create_empty(size.x, size.y, false, Image.FORMAT_RGB8)
	img.fill(c)
	var path := dir.path_join(name)
	if name.ends_with(".webp"):
		SaveFiles.write_bytes(path, img.save_webp_to_buffer(false))
	else:
		img.save_png(path)
	return path


func new_view(view_size: Vector2) -> Node:
	var view := View.new()
	view.size = view_size
	root.add_child(view)
	view.set_process(false)
	view.renderer = FrameFeed.new()
	return view


## The view takes `image` as its newest frame, the way frames arrive from the renderer.
func show_frame(view: Node, image: Image, generation := 1) -> void:
	view.renderer.frame = frame_of(image, generation)
	view._take_frame()


# --- same frame -------------------------------------------------------------------------------

## A save's two pictures are of one moment: the backdrop made later (off the app's thread, after
## the session has saved) is still the frame the thumbnail came from, though the view has since
## shown a newer one.
func test_same_frame() -> void:
	var view := new_view(Vector2(640, 360))
	show_frame(view, solid(64, 36, Color.RED))
	var got := []
	view.capture_pair_async(Vector2i(32, 16), func(thumb, backdrop): got.append([thumb, backdrop]), 1280)
	check(got.size() == 1 and got[0][0] != null and not got[0][1].is_empty(), "same frame: the capture brought a thumbnail and a backdrop's makings")
	if got.size() != 1 or got[0][0] == null or got[0][1].is_empty():
		view.queue_free()
		return
	var thumb: Image = got[0][0]
	var thumb_hue := hue(thumb.get_pixel(thumb.get_width() / 2, thumb.get_height() / 2))
	# The world goes on: the next frame arrives before the save's files are written.
	show_frame(view, solid(64, 36, Color.BLUE))
	var makings: Dictionary = got[0][1].duplicate()
	makings["width"] = 1280
	makings["quality"] = 0.9
	var made := decode_webp(SaveFiles.backdrop_bytes(makings))
	var made_hue := hue(made.get_pixel(made.get_width() / 2, made.get_height() / 2)) if made != null else "none"
	check(thumb_hue == "red" and made_hue == "red",
		"same frame: the backdrop is the thumbnail's frame (red), not the frame shown since (thumbnail %s, backdrop %s)" % [thumb_hue, made_hue])
	view.queue_free()
	await process_frame


# --- never scaled up --------------------------------------------------------------------------

## A framed view whose frame is smaller than the screen: the backdrop is at most the frame's own
## width (the configured width is a ceiling, never a size to scale up to).
func test_small_frame_not_upscaled() -> void:
	var view := new_view(Vector2(1920, 1080))
	show_frame(view, quadrants(192, 108))
	var got := []
	view.capture_pair_async(Vector2i(320, 160), func(thumb, backdrop): got.append([thumb, backdrop]), 1280)
	var makings: Dictionary = got[0][1].duplicate() if got.size() == 1 else {}
	makings["width"] = 1280
	makings["quality"] = 0.9
	var made := decode_webp(SaveFiles.backdrop_bytes(makings))
	check(made != null and made.get_width() <= 192,
		"never scaled up: a 192 px frame on a 1920 px view keeps a backdrop at most 192 px wide (got %s)" % [made.get_size() if made else null])
	view.queue_free()
	await process_frame


# --- the shell's autosave picture refresh, end to end -----------------------------------------

class FakeSession extends RefCounted:
	var live := true
	var home_path := ""
	var generation := 1
	var notices: Array = []
	func status() -> Dictionary:
		return {"running": live, "paused": true, "saving": false, "loading": false, "generation": generation}
	func founding() -> Dictionary:
		return {"state": "done"}
	func home() -> String:
		return home_path
	func attach_home(path: String) -> void:
		home_path = path
	func pause() -> void:
		pass
	func resume() -> void:
		pass
	func cancel() -> void:
		pass
	func close() -> void:
		live = false
	func query(_kind: String, _args):
		return {}
	func query_send(_kind: String, _args) -> int:
		return 1
	func take_reply(_ticket: int) -> Dictionary:
		return {"state": "lost", "why": "fake session"}
	func take_notices() -> Array:
		var result := notices
		notices = []
		return result
	func take_save_notices() -> Array:
		return []
	func autosave() -> String:
		return ""
	func save(_path: String) -> void:
		pass


func start_main(dir: String):
	var main = MAIN.instantiate()
	main.saves_root = dir.path_join("saves")
	main.settings_path = dir.path_join("shell.cfg")
	main.autoload = false
	main.quit_hook = func(): pass
	root.add_child(main)
	await process_frame
	return main


## The shell's autosave picture refresh writes both pictures from the frame shown: they agree
## with each other and with the frame (quadrants in place), the backdrop is the configured width
## (the frame is wider) and a lower configured quality gives a smaller file of the same picture.
func test_autosave_refresh(dir: String) -> void:
	var main = await start_main(dir)
	var fake := FakeSession.new()
	fake.home_path = main.saves.path_of("World 1 (autosave)")
	DirAccess.make_dir_recursive_absolute(fake.home_path)
	main.session = fake
	var view: Node = main.world_view
	view.set_process(false)
	view.renderer = FrameFeed.new()
	# The fixed (framed) view: the frames below are framed ones, not the free camera's.
	view.free_camera = false
	# The headless window is tiny; the view is given a screen's shape (16:9) to frame.
	view.size = Vector2(800, 450)
	var vs: Vector2 = view.size
	check(vs.x >= 200 and vs.y >= 100, "refresh: the shell's view has a size to frame (%s)" % [vs])
	# A frame of the view's shape, wider than the configured width, with fine noise in each
	# quadrant so the encoder's quality shows in the bytes.
	var fw := 320
	var fh := maxi(roundi(fw * vs.y / vs.x), 2)
	var img := quadrants(fw, fh)
	var rng := RandomNumberGenerator.new()
	rng.seed = 7
	for y in fh:
		for x in fw:
			var c := img.get_pixel(x, y)
			var k := 0.85 + 0.15 * rng.randf()
			img.set_pixel(x, y, Color(c.r * k, c.g * k, c.b * k))
	show_frame(view, img)
	main.settings.set_value("saves", "backdrop_width", 200)
	var sizes := []
	for quality in [1.0, 0.05]:
		main.settings.set_value("saves", "backdrop_quality", quality)
		for f in ["thumb.png", SaveFiles.BACKDROP]:
			DirAccess.remove_absolute(fake.home_path.path_join(f))
		main.pending_thumbnail = {"path": fake.home_path, "generation": fake.generation}
		main._refresh_autosave_thumbnail()
		var both_written := func() -> bool:
			return main._thumbnail_job == 0 and FileAccess.file_exists(fake.home_path.path_join("thumb.png")) \
				and FileAccess.file_exists(fake.home_path.path_join(SaveFiles.BACKDROP))
		var wrote: bool = await until(both_written)
		check(wrote, "refresh (quality %s): the autosave's thumbnail and backdrop written" % quality)
		if not wrote:
			break
		var bytes := FileAccess.get_file_as_bytes(fake.home_path.path_join(SaveFiles.BACKDROP))
		sizes.append(bytes.size())
		if quality != 1.0:
			continue
		var made := decode_webp(bytes)
		var thumb := Image.load_from_file(fake.home_path.path_join("thumb.png"))
		check(made != null and made.get_width() == 200 and absi(made.get_height() - roundi(200 * vs.y / vs.x)) <= 1,
			"refresh: the backdrop is shell.cfg's 200 px across, the view's shape (%s for a %s view)" % [made.get_size() if made else null, vs])
		var content := content_of(thumb)
		var thumb_hues := quarter_hues(thumb, content[0], content[1])
		var made_hues := quarter_hues(made) if made != null else []
		check(made_hues == ["red", "green", "blue", "yellow"] and thumb_hues == made_hues,
			"refresh: thumbnail and backdrop show the same frame the right way up (thumbnail %s, backdrop %s)" % [thumb_hues, made_hues])
	check(sizes.size() == 2 and sizes[1] < sizes[0],
		"refresh: a lower configured quality writes a smaller backdrop (bytes at 1.0, 0.05: %s)" % [sizes])
	main.queue_free()
	await process_frame


# --- the screens ------------------------------------------------------------------------------

func new_title() -> Control:
	var title = load("res://ui/main_screen.tscn").instantiate()
	root.add_child(title)
	return title


static func slot_of(dir: String) -> Dictionary:
	var thumb := dir.path_join("thumb.png")
	var backdrop := dir.path_join(SaveFiles.BACKDROP)
	return {"name": dir.get_file(), "meta": {},
		"thumb": thumb if FileAccess.file_exists(thumb) else "",
		"backdrop": backdrop if FileAccess.file_exists(backdrop) else ""}


func shows(rect: TextureRect, size: Vector2) -> Callable:
	return func(): return rect.texture != null and rect.texture.get_size() == size


## A backdrop.webp that is empty or not a picture (a write cut short, a damaged disk) is no
## backdrop: the save's thumbnail shows, not the stand-in.
func test_damaged_backdrop(dir: String) -> void:
	var title := new_title()
	var world: TextureRect = title.get_node("World")
	for damage in ["empty", "garbage"]:
		var slot := dir.path_join(damage)
		picture(slot, "thumb.png", Vector2i(8, 4), Color.DARK_CYAN)
		var f := FileAccess.open(slot.path_join(SaveFiles.BACKDROP), FileAccess.WRITE)
		if damage == "garbage":
			f.store_buffer("RIFF____WEBPVP8 not a picture".to_utf8_buffer())
		f.close()
		title.show_save(slot_of(slot))
		check(await until(shows(world, Vector2(8, 4))),
			"damaged backdrop (%s): the save's thumbnail shows (shown: %s)" % [damage, world.texture.get_size() if world.texture else null])
	title.queue_free()
	await process_frame


## A decode overtaken by another save's picture, or by no save, is never shown when it lands.
func test_overtaken_decode(dir: String) -> void:
	var a := dir.path_join("A")
	var b := dir.path_join("B")
	picture(a, SaveFiles.BACKDROP, Vector2i(48, 24), Color.ORANGE)
	picture(b, "thumb.png", Vector2i(8, 4), Color.DARK_CYAN)
	var title := new_title()
	var world: TextureRect = title.get_node("World")
	var stand_in := world.texture
	title.show_save(slot_of(a))
	title.show_save(slot_of(b))
	check(await until(shows(world, Vector2(8, 4))), "overtaken: the save shown last (B) is the one behind the title")
	await until(func(): return title.backdrop._tasks.is_empty())
	await process_frame
	check(world.texture != null and world.texture.get_size() == Vector2(8, 4),
		"overtaken: A's decode landing later does not replace B's picture (shown: %s)" % [world.texture.get_size() if world.texture else null])
	# A fresh path for A, so the cache cannot answer at once and its decode is still on its way.
	var a2 := dir.path_join("A2")
	picture(a2, SaveFiles.BACKDROP, Vector2i(40, 20), Color.ORANGE)
	title.show_save(slot_of(a2))
	title.show_save({})
	await until(func(): return title.backdrop._tasks.is_empty())
	await process_frame
	check(world.texture == stand_in, "overtaken: Continue with no save after a decode was asked keeps the stand-in")
	title.queue_free()
	await process_frame


## A slot saved again (the same folder, a new picture) shows its new picture behind the title
## and the loading screen, never the old one kept from before.
func test_saved_again(dir: String) -> void:
	var slot := dir.path_join("World 3")
	picture(slot, SaveFiles.BACKDROP, Vector2i(40, 20), Color.ORANGE)
	var title := new_title()
	var world: TextureRect = title.get_node("World")
	title.show_save(slot_of(slot))
	check(await until(shows(world, Vector2(40, 20))), "saved again: the first picture shows")
	title.queue_free()
	await process_frame
	# Saved again moments later: a new picture in the same place.
	picture(slot, SaveFiles.BACKDROP, Vector2i(24, 12), Color.PURPLE)
	var title2 := new_title()
	var world2: TextureRect = title2.get_node("World")
	title2.show_save(slot_of(slot))
	check(await until(shows(world2, Vector2(24, 12))),
		"saved again: the title shows the new picture (shown: %s)" % [world2.texture.get_size() if world2.texture else null])
	title2.queue_free()
	var loading = load("res://ui/loading_screen.tscn").instantiate()
	root.add_child(loading)
	var lworld: TextureRect = loading.get_node("World")
	loading.close()
	loading.open("Opening", true, slot)
	var old_seen := lworld.texture != null and lworld.texture.get_size() == Vector2(40, 20)
	check(not old_seen and await until(shows(lworld, Vector2(24, 12))), "saved again: the loading screen shows the new picture, never the old")
	loading.queue_free()
	await process_frame


## The loading screen the shell opens for a save by name shows that save's picture (not the
## title's last one); a save with no folder shows the stand-in; a world running behind it shows
## through.
func test_loading_by_name(dir: String) -> void:
	var main = await start_main(dir)
	var fake := FakeSession.new()
	fake.live = false
	main.session = fake
	picture(main.saves.path_of("Alpha"), SaveFiles.BACKDROP, Vector2i(40, 20), Color.ORANGE)
	picture(main.saves.path_of("Beta"), SaveFiles.BACKDROP, Vector2i(24, 12), Color.PURPLE)
	picture(main.saves.path_of("Beta"), "thumb.png", Vector2i(8, 4), Color.DARK_CYAN)
	var loading: Control = main.loading
	var lworld: TextureRect = loading.get_node("World")
	var stand_in: Texture2D = lworld.texture
	# The title last decoded Alpha's picture.
	main.menu.main_screen.show_save(slot_of(main.saves.path_of("Alpha")))
	await until(shows(main.menu.main_screen.get_node("World"), Vector2(40, 20)))
	main._open_loading("Beta", "Opening \"Beta\"")
	check(loading.visible and lworld.visible and await until(shows(lworld, Vector2(24, 12))),
		"loading by name: Beta's own backdrop behind the scrim (shown: %s)" % [lworld.texture.get_size() if lworld.texture else null])
	loading.close()
	main._open_loading("Gone", "Opening \"Gone\"")
	await process_frame
	check(lworld.visible and lworld.texture == stand_in, "loading by name: a save with no folder shows the stand-in")
	loading.close()
	fake.live = true
	main.world_view.frame_generation = 3
	main._open_loading("Alpha", "Opening \"Alpha\"")
	check(loading.visible and not lworld.visible, "loading by name: with a world running and drawn, the world shows through")
	loading.close()
	fake.live = false
	main.queue_free()
	await process_frame
