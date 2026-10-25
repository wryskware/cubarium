extends SceneTree
## SUMMON-2 pictures: the pause menu's Summon colonists locked (with the check's words under
## it) and unlocked, the menu by itself over its editor stand-in picture. Needs a renderer, so
## it runs on a private display (never on Wrysk's screen):
##   LIBGL_ALWAYS_SOFTWARE=1 scripts/hidden.sh godot --path game --display-driver x11 \
##       --rendering-method gl_compatibility --resolution 1920x1080 \
##       --script res://tests/summon_shots.gd -- --out DIR
## Writes DIR/summon-1-locked-food.png, DIR/summon-2-locked-pack.png, DIR/summon-3-unlocked.png,
## then `python3 game/tests/summon_sheet.py DIR` makes DIR/summon-sheet.png.
##
## The words are the readiness check's own (`colony::readiness::Readiness::why`) at the shipped
## knobs: a bare world (no prey, no fruit), and a world whose every dry site is near a pack.

const MenuScene := preload("res://ui/pause_menu.tscn")
const WHY_FOOD := "Not ready for colonists yet: too little prey to hunt within 30 m (0.0 of the 1.5 days of food it should give); too little fruit within 30 m (0.00 of the 0.15 days of food it should give); too little food within 30 m (0.0 of 3.0 days for 3 colonists)."
const WHY_PACK := "Not ready for colonists yet: every landing site is within 10 m of a Veilhound den or pack."

var out := ""


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	for i in args.size() - 1:
		if args[i] == "--out":
			out = args[i + 1]
	if out == "":
		out = OS.get_user_data_dir().path_join("summon-shots")
	DirAccess.make_dir_recursive_absolute(out)
	run()


func run() -> void:
	var menu = MenuScene.instantiate()
	root.add_child(menu)
	await frames(3)
	menu.open(true)
	# The stand-in picture behind the scrim, as the editor shows it (no live world here).
	menu._world.visible = true
	menu.set_summon(true, false, WHY_FOOD)
	await frames(4)
	await shot("summon-1-locked-food")
	menu.set_summon(true, false, WHY_PACK)
	await frames(4)
	await shot("summon-2-locked-pack")
	menu.set_summon(true, true, "")
	menu.focus_first()
	await frames(4)
	await shot("summon-3-unlocked")
	print("SUMMON SHOTS done: ", out)
	menu.queue_free()
	await frames(2)
	quit(0)


func shot(name: String) -> void:
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	img.save_png(out.path_join(name + ".png"))
	print("SHOT ", out.path_join(name + ".png"))


func frames(n: int) -> void:
	for i in n:
		await process_frame
