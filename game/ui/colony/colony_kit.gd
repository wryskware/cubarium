extends RefCounted
## The neon kit's components, made in code for the colony HUD (ORDERS-UI-SHELL), as they are
## in ui/neon/gallery.tscn: nothing here restyles them. Each maker names the kit piece.

const NeonButtonScript := preload("res://ui/neon/neon_button.gd")
const NeonLabelScript := preload("res://ui/neon/neon_label.gd")
const DotSlider := preload("res://ui/neon/neon_dot_slider.gd")
const DotProgress := preload("res://ui/neon/neon_dot_progress.gd")
const Checkbox := preload("res://ui/neon/neon_checkbox.gd")


## A kit Label in theme variation `variation` (SmallText, ChromeLabel, Keycap, ...).
static func label(text: String, variation: StringName = &"SmallText") -> Label:
	var l := Label.new()
	l.theme_type_variation = variation
	l.text = text
	l.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
	l.mouse_filter = Control.MOUSE_FILTER_IGNORE
	return l


## A kit box: NoticeBox (the notices' panel) or InnerBox, with the notice's margins.
static func box(variation: StringName = &"NoticeBox", margins := Vector4i(14, 8, 16, 8)) -> PanelContainer:
	var p := PanelContainer.new()
	p.theme_type_variation = variation
	var m := MarginContainer.new()
	m.name = "Margin"
	m.mouse_filter = Control.MOUSE_FILTER_IGNORE
	m.add_theme_constant_override("margin_left", margins.x)
	m.add_theme_constant_override("margin_top", margins.y)
	m.add_theme_constant_override("margin_right", margins.z)
	m.add_theme_constant_override("margin_bottom", margins.w)
	p.add_child(m)
	return p


## A NeonButton of `variation` (Chip, ListRow, SecondaryButton, MainButton) holding its
## content row; `text` goes in a NeonLabel with the variation's text looks.
static func button(variation: StringName, text: String, toggle := false) -> BaseButton:
	var b := BaseButton.new()
	b.set_script(NeonButtonScript)
	b.theme_type_variation = variation
	b.toggle_mode = toggle
	b.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	var content := HBoxContainer.new()
	content.name = "Content"
	content.mouse_filter = Control.MOUSE_FILTER_IGNORE
	content.theme_type_variation = {&"Chip": &"ChipContent", &"ListRow": &"RowContent"}.get(variation, &"ButtonContent")
	b.add_child(content)
	if text != "":
		var looks: Array = {
			&"Chip": [&"ChipText", &"ChipTextSelected"],
			&"ListRow": [&"ListText", &"ListTextSelected"],
			&"SecondaryButton": [&"ButtonLabelSecondary", &"ButtonLabelSecondary"],
			&"MainButton": [&"ButtonLabelMain", &"ButtonLabelMainPressed"],
		}.get(variation, [&"SmallText", &"SmallText"])
		var l := Label.new()
		l.set_script(NeonLabelScript)
		l.name = "Text"
		l.text = text
		l.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
		l.mouse_filter = Control.MOUSE_FILTER_IGNORE
		l.set("look", looks[0])
		l.set("pressed_look", looks[1])
		content.add_child(l)
	return b


static func button_text(b: BaseButton) -> Label:
	return b.get_node_or_null("Content/Text") as Label


static func content(b: BaseButton) -> HBoxContainer:
	return b.get_node("Content") as HBoxContainer


## The kit's dot slider with stops `names`.
static func dot_slider(names: PackedStringArray, index: int) -> Control:
	var s := Control.new()
	s.set_script(DotSlider)
	s.set("stops", names)
	s.set("index", index)
	return s


## The kit's dot-row progress, small, without its percentage.
static func dot_row(value: float, width := 42) -> Control:
	var p := Control.new()
	p.set_script(DotProgress)
	p.set("small", true)
	p.set("show_percent", false)
	p.set("value", clampf(value, 0.0, 1.0))
	p.custom_minimum_size = Vector2(width, 0)
	p.mouse_filter = Control.MOUSE_FILTER_IGNORE
	p.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	return p


static func checkbox(text: String) -> BaseButton:
	var c := BaseButton.new()
	c.set_script(Checkbox)
	c.toggle_mode = true
	c.set("text", text)
	return c
