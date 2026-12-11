shader_type canvas_item;
render_mode unshaded, blend_disabled;

uniform sampler2D feed : hint_screen_texture, repeat_disable, filter_linear_mipmap;
uniform vec4 ink : source_color;
uniform float tear : hint_range(0, 1);
uniform float mono : hint_range(0, 1);
uniform float blur : hint_range(0, 1);
uniform float jump;

// The storyboard's eighteen 60 px slices and sideways shifts on a 1920 px feed.
const float shifts[18] = {0., -140., 60., 0., 310., -40., 0., 0., -260.,
	90., 0., 520., -30., 0., -90., 200., 0., -400.};

void fragment() {
	vec2 uv = SCREEN_UV;
	int band = min(int(uv.y * 18.), 17);
	int slice = (band + int(jump) * 5) % 18;
	uv.x -= tear * shifts[slice] / 1920.;
	vec3 picture = textureLod(feed, uv, blur * 2.7).rgb;
	float grey = dot(picture, vec3(0.2126, 0.7152, 0.0722));
	grey = clamp(((grey - 0.5) * 1.35 + 0.5) * 0.95, 0., 1.);
	picture = mix(picture, ink.rgb * grey, mono);
	float scan = 1. - step(2., mod(SCREEN_UV.y * 1080., 6.));
	picture *= 1. - mono * scan * 0.42;
	if (slice == 4 || uv.x < 0. || uv.x > 1.) {
		picture *= 1. - tear;
	}
	COLOR = vec4(picture, 1.);
}
