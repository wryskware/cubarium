extends SceneTree
## S1 BRIDGE-REUSE headless mechanism test: `WorldRenderer` reuses two `PackedByteArray` slots
## in place and `WorldView` reuses one `Image` across a sequence of frames and across resolution
## changes without mutating the shown frame or changing any pixel.
## Run headless: scripts/hidden.sh godot --headless --path game --script res://tests/bridge_reuse_test.gd

const View := preload("res://world/world_view.gd")
var failures := 0


func check(ok: bool, message: String) -> void:
	print(("PASS " if ok else "FAIL ") + message)
	if not ok:
		failures += 1


func _initialize() -> void:
	run.call_deferred()


func make_rgba(w: int, h: int, seed: int) -> PackedByteArray:
	var n := w * h * 4
	var out := PackedByteArray()
	out.resize(n)
	for i in n:
		out[i] = (seed * 53 + i * 37 + 19) & 0xff
	return out


func same_capture(got: Image, expected_bytes: PackedByteArray, w: int, h: int) -> bool:
	var want := Image.create_from_data(w, h, false, Image.FORMAT_RGBA8, expected_bytes)
	return got.get_width() == w and got.get_height() == h and got.get_data() == want.get_data()


func run() -> void:
	var view := View.new()
	var w0 := 6
	var h0 := 4
	view.size = Vector2(w0 * 4, h0 * 4)
	root.add_child(view)
	await process_frame
	view.set_process(false)
	var renderer := WorldRenderer.new()
	view.renderer = renderer

	var image_id := 0
	var texture_id := 0
	var prev_in_place := 0
	for i in 8:
		var expected := make_rgba(w0, h0, i + 1)
		renderer.stage_test_frame(w0, h0, expected, 1, i)
		view._take_frame()
		var s: Dictionary = renderer.stats()
		var resizes := int(s["bridge_resizes"])
		var in_place := int(s["bridge_in_place"])
		if i == 0:
			image_id = view._image.get_instance_id()
			texture_id = view._texture.get_instance_id()
			check(resizes == 1 and in_place == 0,
				"frame 0 sizes slot 0 once (resizes=%d in_place=%d)" % [resizes, in_place])
		elif i == 1:
			check(resizes == 2 and in_place == 0,
				"frame 1 sizes slot 1 once (resizes=%d in_place=%d)" % [resizes, in_place])
		elif i == 2:
			# In --headless, RendererDummy::texture_2d_initialize (called by create_from_image on
			# frame 0) keeps a duplicate Image referencing frame 0's CowData; slot 0 detaches once
			# on frame 2 without resizing, and from frame 3 on both slots write in place every frame.
			check(resizes == 2,
				"frame 2 does not resize either slot (resizes=%d in_place=%d)" % [resizes, in_place])
		else:
			check(resizes == 2 and in_place == prev_in_place + 1,
				"frame %d writes in place without reallocating (resizes=%d in_place=%d)" % [i, resizes, in_place])
		prev_in_place = in_place
		check(view._image.get_instance_id() == image_id, "frame %d reuses the same Image instance" % i)
		check(view._texture.get_instance_id() == texture_id, "frame %d reuses the same ImageTexture at %dx%d" % [i, w0, h0])
		check(view._image.get_data() == expected, "frame %d Image bytes match expected RGBA" % i)
		check(same_capture(view.capture(Vector2i(w0, h0)), expected, w0, h0), "frame %d capture pixels match expected RGBA" % i)

	# No tearing: taking the next frame into the bridge before _image.set_data must never touch
	# the bytes currently held by _image.
	var shown_before := view._image.get_data()
	var next_bytes := make_rgba(w0, h0, 99)
	renderer.stage_test_frame(w0, h0, next_bytes, 1, 8)
	var taken: Dictionary = renderer.take_frame()
	check(view._image.get_data() == shown_before, "writing next frame into bridge slot leaves shown Image untouched")
	check(taken["rgba"] == next_bytes, "taken frame carries next frame's bytes")
	check(int(renderer.stats()["bridge_in_place"]) == prev_in_place + 1, "staging into inactive slot wrote in place")
	view._image.set_data(w0, h0, false, Image.FORMAT_RGBA8, taken["rgba"])
	view._texture.update(view._image)
	taken = {}

	# Resolution changes: each new size reallocates once per slot (2 resizes total for the new
	# resolution) and then writes in place again, still reusing the single Image object.
	var expected_resizes := int(renderer.stats()["bridge_resizes"])
	for spec in [[10, 6, 2, 200], [4, 3, 3, 300]]:
		var w: int = spec[0]
		var h: int = spec[1]
		var gen: int = spec[2]
		var base_seed: int = spec[3]
		view.size = Vector2(w * 4, h * 4)
		var tex_at_size := 0
		prev_in_place = int(renderer.stats()["bridge_in_place"])
		for i in 6:
			var expected := make_rgba(w, h, base_seed + i)
			renderer.stage_test_frame(w, h, expected, gen, i)
			view._take_frame()
			if i < 2:
				expected_resizes += 1
			if i == 0:
				tex_at_size = view._texture.get_instance_id()
			var s: Dictionary = renderer.stats()
			var resizes := int(s["bridge_resizes"])
			var in_place := int(s["bridge_in_place"])
			if i < 3:
				check(resizes == expected_resizes,
					"resize %dx%d frame %d reallocates once per slot (resizes=%d)" % [w, h, i, resizes])
			else:
				check(resizes == expected_resizes and in_place == prev_in_place + 1,
					"resize %dx%d frame %d reuses slot in place (resizes=%d in_place=%d)" % [w, h, i, resizes, in_place])
			prev_in_place = in_place
			check(view._image.get_instance_id() == image_id,
				"resize %dx%d frame %d still reuses the single Image instance" % [w, h, i])
			check(view._texture.get_instance_id() == tex_at_size,
				"resize %dx%d frame %d reuses ImageTexture after resize" % [w, h, i])
			check(view._image.get_width() == w and view._image.get_height() == h and view._image.get_data() == expected,
				"resize %dx%d frame %d Image dimensions and bytes match" % [w, h, i])
			check(same_capture(view.capture(Vector2i(w, h)), expected, w, h),
				"resize %dx%d frame %d capture pixels match" % [w, h, i])

	view.queue_free()
	await process_frame
	quit(0 if failures == 0 else 1)
