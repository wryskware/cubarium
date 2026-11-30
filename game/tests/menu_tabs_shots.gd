extends SceneTree
## MENU-TABS pictures: the tabbed page's Populations tab (Lanternjaw picked, a day's span) and
## Colonists tab (colonist 419 picked, Follow focused) over round 5's backdrop, with the
## mockup's sample (tests/menu_tabs_fixture.gd), for side-by-side sheets with the mockup.
## Never a window on the screen; the renderer on the RTX 5090:
##   MESA_VK_DEVICE_SELECT='10de:2b85!' scripts/hidden.sh godot --path game --resolution 1920x1080 \
##       --script res://tests/menu_tabs_shots.gd -- --backdrop design/ui/round5/assets/world-locked.jpg --out DIR
## Writes DIR/populations.png, DIR/populations-10d.png, DIR/colonists.png and
## DIR/colonists-none.png; game/tests/menu_tabs_sheet.py puts them beside the mockup's.

const Fixture := preload("res://tests/menu_tabs_fixture.gd")
const PageScene := preload("res://ui/tabbed_page/tabbed_page.tscn")

var backdrop := ""
var out := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		match args[i]:
			"--backdrop": backdrop = args[i + 1]
			"--out": out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("menu_tabs")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var back := TextureRect.new()
	back.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	back.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_COVERED
	back.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	back.texture_filter = CanvasItem.TEXTURE_FILTER_NEAREST
	var img := Image.load_from_file(backdrop) if backdrop != "" else null
	if img != null:
		back.texture = ImageTexture.create_from_image(img)
	root.add_child(back)
	var shell = Fixture.shell()
	root.add_child(shell)
	var page: Control = PageScene.instantiate()
	page.shell = shell
	root.add_child(page)
	await _frames(2)

	page.open("populations", true)
	page.populations.select("lanternjaw")
	page.populations.row("lanternjaw").grab_focus()
	page.get_viewport().gui_release_focus()
	await _shot("populations")
	page.populations.set_span(2)
	await _shot("populations-10d")
	page.populations.set_span(1)
	page.close()

	page.colonists.selected = 419
	page.open("colonists", true)
	await _frames(2)
	page.colonists.get_node("Columns/Detail/Stack/Actions/Follow").grab_focus()
	await _shot("colonists")
	page.close()
	page.colonists.selected = -1
	page.open("colonists", true)
	await _shot("colonists-none")
	print("MENU TABS SHOTS done: %s" % out)
	quit(0)


func _frames(n: int) -> void:
	for i in n:
		await process_frame


func _shot(name: String) -> void:
	await _frames(4)
	await RenderingServer.frame_post_draw
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	print("wrote " + path)
