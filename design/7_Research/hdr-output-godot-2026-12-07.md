---
design_status: exploration
last_reviewed: 2026-12-07
---

# HDR Display Output: Godot 4.7 (Linux/Wayland) and Rust wgpu Hand-off

Plain game: the render core already draws linear light in `Rgba16Float`; with HDR output on, the resolve maps linear scene radiance to display-referred linear light (`1.0` = paper white, headroom up to `peak_nits / paper_white_nits`) into an `Rgba16Float` output texture, hands that 16-bit float frame to Godot over the existing Vulkan external-memory share (or RGBA16F byte fallback), and Godot presents it on an HDR-enabled Wayland window while keeping SDR bit-for-bit unchanged when off.

## 1. Godot 4.7 HDR output on Linux / Wayland

Verified against Godot 4.7 documentation (`docs.godotengine.org`), Godot source (`platform/linuxbsd/wayland/wayland_thread.h`, `servers/rendering/`), and the installed `/usr/bin/godot` (`4.7.2.stable.arch_linux.ed1daf0bf`):

- **Platform and renderer requirements:** Godot 4.7 introduced native HDR display output on Forward+ and Mobile renderers (not Compatibility/OpenGL). On Linux it is supported **only on Wayland** (Vulkan); X11 and Xwayland do not support HDR output (`game/project.godot` already sets `display_server/driver.linuxbsd="wayland"`).
- **Wayland protocol (`wp_color_management_v1`):** Godot binds `wp_color_manager_v1`, `wp_color_management_surface_v1`, and `wp_color_management_surface_feedback_v1` to negotiate the compositor's color profile and read recommended `reference_luminance` (paper white, nits) and `target_max_luminance` (peak, nits) (`platform/linuxbsd/wayland/wayland_thread.h`). Note: if compositor calibration reports `reference_luminance >= target_max_luminance`, Godot reports no HDR headroom (`output_max_linear_value == 1.0`, `window_is_hdr_output_supported()` false) and falls back to SDR.
- **Window / Viewport / DisplayServer APIs (present in Godot 4.7.2):**
  - Project settings: `display/window/hdr/request_hdr_output` and `rendering/viewport/hdr_2d` (requesting HDR output forces `use_hdr_2d` on the main viewport, with a warning if `hdr_2d` is unset in project settings).
  - Runtime controls (needed so HDR stays off by default behind a setting):
    - `Viewport.use_hdr_2d` (`RenderingServer.viewport_set_use_hdr_2d(vp, bool)`): switches the 2D canvas framebuffer from 8-bit sRGB-encoded `R8G8B8A8_UNORM` to linear 16-bit float `R16G16B16A16_SFLOAT`.
    - `Window.hdr_output_requested` / `DisplayServer.window_request_hdr_output(enable, window_id)`: requests an HDR swapchain when on an HDR-capable Wayland output; dynamically switches between HDR and SDR if the window moves between monitors.
    - Luminance queries & overrides on `DisplayServer` / `Window`:
      - `Window.get_output_max_linear_value()` / `DisplayServer.window_get_output_max_linear_value(id)` and signal `Window.output_max_linear_value_changed`: returns the display's available linear peak relative to reference white (`max_luminance / reference_luminance`, `1.0` in SDR).
      - `DisplayServer.window_is_hdr_output_supported(id)` / `window_is_hdr_output_enabled(id)`.
      - `DisplayServer.window_get_hdr_output_current_reference_luminance(id)` / `window_set_hdr_output_reference_luminance(nits, id)`.
      - `DisplayServer.window_get_hdr_output_current_max_luminance(id)` / `window_set_hdr_output_max_luminance(nits, id)`.
- **Color space and blit convention:** Godot's `use_hdr_2d` 2D buffer is **linear Rec.709 / extended-sRGB** where `1.0` equals SDR reference white (`reference_luminance`, paper white) and values `> 1.0` represent HDR highlights up to `output_max_value` (`output_max_linear_value`). In Godot 4.7.2's swapchain blit shader (`COLOR_SPACE_REC709_LINEAR`), linear values are clamped to `[0.0, data.output_max_value]` and scaled by `data.reference_multiplier` before swapchain output; when the window is on an SDR display (`COLOR_SPACE_REC709_NONLINEAR_SRGB`), Godot applies `linear_to_srgb()` automatically. Standard 2D UI (`CanvasItem` colors, fonts, 8-bit PNG/RGBA8 textures) is decoded to `[0.0, 1.0]` linear, keeping UI at comfortable paper-white brightness.

## 2. wgpu render core and frame hand-off requirements

Verified against `wgpu` docs (`wgpu::TextureFormat::Rgba16Float`, `wgpu::TextureUsages`) and the live Cubarium pipeline:

- **Current pipeline check:**
  - `crates/cubarium-gpu/src/wgpu_backend/render_core.rs:3304-3324`: scene targets (`colour`, `final_`, `wet`, `final_wet`, `life`) are already `Rgba16Float` linear; the resolve output `t.srgb` is `Rgba8UnormSrgb` (`RENDER_ATTACHMENT | COPY_SRC`, view format `Rgba8Unorm` for `image_aa`).
  - `crates/cubarium-gpu/shaders/rcore_post.wgsl:64-67`: `@fragment fn resolve` currently copies `colourIn` straight into the `Rgba8UnormSrgb` attachment (hardware clamps to `[0, 1]` and encodes sRGB).
  - **Existing GPU hand-off:** `crates/cubarium-gpu/src/handoff_vk.rs` + `handoff_pool.rs` + `game/world/world_view.gd:422-685` ALREADY pass live frames on the GPU via `VK_KHR_external_memory_fd` (`OPAQUE_FD`) into Godot `RenderingDevice.texture_create_from_extension` -> `Texture2DRD`, with a CPU `ReadbackRing` -> `Image` fallback (`world_view.gd:1561-1576`). Both paths currently hardcode 4-byte-per-pixel RGBA8 (`vk::Format::R8G8B8A8_UNORM`, `DATA_FORMAT_R8G8B8A8_UNORM`, `Image.FORMAT_RGBA8`).
- **What must change for HDR output (when enabled):**
  1. **Output target & resolve pipeline:** Add an `Rgba16Float` output target (`RENDER_ATTACHMENT | COPY_SRC`, guaranteed supported by wgpu/Vulkan for render attachment, copy source, and sampling) and an HDR resolve pipeline targeting `Rgba16Float` with a dedicated HDR tone-mapping function alongside the SDR path. Inputs are linear Rec.709 scene radiance; outputs are display-referred linear Rec.709 where `1.0` = paper white (`hdr_paper_white_nits`) and highlights roll smoothly toward `peak_linear = hdr_peak_nits / hdr_paper_white_nits` (respecting the display's headroom). When `image_aa` is active alongside HDR, either run AA on the SDR path or skip 8-bit `image_aa` on HDR frames (since FXAA/SMAA read `Rgba8Unorm` encoded targets).
  2. **Vulkan GPU hand-off (`handoff_vk.rs` / `handoff_pool.rs`):** Parameterize shared image format (`SharedFormat::Rgba8` = `VK_FORMAT_R8G8B8A8_UNORM` vs `SharedFormat::Rgba16Float` = `VK_FORMAT_R16G16B16A16_SFLOAT`), probe export/import for `R16G16B16A16_SFLOAT`, start a new generation when format changes, and pass the format to Godot so `world_view.gd` wraps shared slots and `_display`/`_check`/`_scratch` as `RenderingDevice.DATA_FORMAT_R16G16B16A16_SFLOAT` (no sRGB shareable format).
  3. **CPU readback & fallback (`ReadbackRing` / `HostedFrame` / `WorldRenderer` / `world_view.gd`):** Support 8-byte-per-pixel `Rgba16Float` in `ReadbackRing` (row alignment to `COPY_BYTES_PER_ROW_ALIGNMENT`), carry `hdr: bool` (or format tag) on `HostedFrame` and `take_frame()` dict, and construct `Image.FORMAT_RGBAH` (`GL_RGBA16F` / `VK_FORMAT_R16G16B16A16_SFLOAT`) on the CPU path and on async save-thumbnail readbacks (`capture_async` / `capture_pair_async`, converting linear float to sRGB RGBA8 for PNG thumbnails/backdrops).
  4. **Godot window & view:** When the HDR setting is enabled, set `get_viewport().use_hdr_2d = true`, `get_window().hdr_output_requested = true`, apply paper white / peak nits (or follow the compositor's `get_output_max_linear_value()` on `output_max_linear_value_changed`), and draw the `R16G16B16A16_SFLOAT` `Texture2DRD` / `ImageTexture` directly with `material = null` (as live free-camera frames already do). When off, all Godot flags and formats remain SDR (`use_hdr_2d = false`, `hdr_output_requested = false`, RGBA8).

## 3. Sources

- Godot Engine 4.7 Documentation — High Dynamic Range (HDR) Output, `Window`, `Viewport`, `DisplayServer`, `RenderingDevice`, `Texture2DRD`, `Image.FORMAT_RGBAH` (`https://docs.godotengine.org/`).
- Godot Engine source — `platform/linuxbsd/wayland/wayland_thread.h` (`wp_color_manager_v1`, `ColorProfile`), `servers/rendering/renderer_rd/shaders/blit.glsl` (`COLOR_SPACE_REC709_LINEAR`, `output_max_value`, `reference_multiplier`), verified in installed `/usr/bin/godot` (`4.7.2.stable.arch_linux.ed1daf0bf`).
- `wgpu` API documentation (`https://docs.rs/wgpu/latest/wgpu/enum.TextureFormat.html#variant.Rgba16Float`, `TextureUsages::RENDER_ATTACHMENT | COPY_SRC`).
- Cubarium repository: `crates/cubarium-gpu/src/wgpu_backend/render_core.rs`, `crates/cubarium-gpu/shaders/rcore_post.wgsl`, `crates/cubarium-gpu/src/handoff_vk.rs`, `crates/cubarium-gpu/src/handoff_pool.rs`, `crates/cubarium-gpu/src/wgpu_backend.rs`, `game/world/world_view.gd`.
