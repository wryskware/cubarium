# Cubarium ComfyUI workflows

API-format graphs for the Stage 2 art pass, validated and run on the local ComfyUI
(`127.0.0.1:8188`, ComfyUI 0.37.0, RTX 5090). **Qwen-Image 2.1 only** — Wrysk,
2026-09-21: no Flux, Z-Image, HiDream or other checkpoint is worth using here.

Run one with the helper rather than editing a file per render:

    python3 art/gen/tools/comfy_run.py art/gen/workflows/<wf>.json --out DIR/0001.png \
        --set 470.inputs.prompt=@prompt.txt --set 475.inputs.seed=201

`--set <node>.inputs.<key>=<value>`; `=@path` reads the value from a file.

Sampling follows Wrysk's 2026-09-21 notes: **cfg 1, euler** (the negative prompt is
unused at cfg 1 — raise cfg only if you actually want one), size in multiples of 32.

| file | role | model files | defaults |
| --- | --- | --- | --- |
| `qwen21-official-t2i.json` | **sprite default** | UNET `qwen_image_2.1_int8_convrot`, CLIP `qwen3vl_8b_int8_convrot` (type `qwen_image`), VAE `qwen_image_2.1_vae_bf16` | The official ComfyUI template `image_qwen_image_2_1_t2i`, exported unchanged except that the `ResolutionSelector` (node 13) is set to `1:1 (Square)` / 1 MP / multiple 32 = 1024×1024. 25 steps, cfg 1, euler/simple. Node 470 is `TextEncodeQwenImage21` (prompt + negative_prompt + resolution), node 475 the seed, node 461 `SaveImageAdvanced` (png, 8-bit). Change size with `--set 13.inputs.aspect_ratio=…` and `--set 13.inputs.megapixels=…`. |
| `qwen21-t2i-wide.json` | plates | same | Hand-built graph at 1792×768 (56×24 blocks of 32, ~1.4 MP), 40 steps, cfg 1, euler/simple. Node 4 is the text encode, node 5 `EmptySD3LatentImage` (size), node 6 the seed. |
| `qwen21-ref-sheet.json` | reference-anchored sheets (turnaround, action, growth) | same models as `qwen21-official-t2i.json` | Official 2.1 graph with references: `TextEncodeQwenImage21` (node 470) takes images on its autogrow input, API names `images.image_1` … `images.image_16`, plus `vae` from node 472; `resolution` (1024) is the reference resize. LoadImage nodes 480, 481 hold refs 1–2; `comfy_run.py --ref a.png --ref b.png` uploads and rewires them (any count; none = no refs). Latent 2048×832 on node 473, 40 steps, cfg 1, euler/simple, seed on 475. Prompt refers to "image 1", "image 2". |
| `qwen-edit-2509-ref.json` | edits, poses, angles, parts | UNET `qwen_image_edit_2509_fp8_e4m3fn` + LoRA `Qwen-Image-Edit-2509-Lightning-4steps-V1.0-bf16` (strength 1.0), CLIP `qwen_2.5_vl_7b_fp8_scaled`, VAE `qwen_image_vae` | 4 steps, cfg 1, euler/simple. Node 5 is `LoadImage`: upload the reference first (`curl -F image=@ref.png -F overwrite=true http://127.0.0.1:8188/upload/image`) and pass its name with `--set 5.inputs.image=<name>`. Node 6 is the edit instruction, node 7 the negative. Superseded for reference-guided generation by `qwen21-ref-sheet.json` (Qwen 2.1 takes references natively). |

## FLUX 3 Klein (added 2026-10-22, plumbing only; not the sprite default)

BFL's FLUX 3 Image Klein (5.6B-class, FLUX Kommunity License; needs ComfyUI >= 0.41, here 0.42.1).
Weights are the BFL "comfy" repo files, int8 ConvRot builds in `/home/wrysk/ComfyUI-Shared/models/`
(`diffusion_models/flux3-image-klein-int8-convrot.safetensors` distilled, `.../flux3-image-klein-base-int8-convrot.safetensors` base,
`text_encoders/qwen3vl_4b_int8_convrot.safetensors`, `vae/flux3-klein-vae.safetensors` = the repo's `vae/flux2-vae.safetensors`,
renamed because the older FLUX.2 VAE of that name differs). All four match the repo's sha256 (checked 2026-10-22). Graph: UNETLoader, CLIPLoader type `flux3`,
`ModelSamplingFlux` (shift 2.77259 = ln 16), `EmptyFlux2LatentImage`, KSampler euler/simple. No prompt upsampler (prompt goes in node 4 verbatim).

| file | role | defaults |
| --- | --- | --- |
| `flux3-klein-distilled-t2i.json` | fast t2i | 16 steps, cfg 1 (fixed; distilled ignores more), 1024x1024. Prompt node 4 `text`, seed node 8, size nodes 6 + 7 (`width`/`height` on both). RTX 5090: 2.0 s per image warm, 18 s with a cold model load. |
| `flux3-klein-base-t2i.json` | full model | 50 steps, cfg 4, otherwise the same. RTX 5090: 12 s per image including model load. |

    python3 art/gen/tools/comfy_run.py art/gen/workflows/flux3-klein-distilled-t2i.json --out DIR/0001.png \
        --set 4.inputs.text=@prompt.txt --set 8.inputs.seed=201

## Hunyuan3D image-to-mesh (added 2026-10-22, shape only)

Tencent Hunyuan3D through ComfyUI's native nodes (`ImageOnlyCheckpointLoader` → `Hunyuan3Dv2Conditioning`/`…MultiView`,
`EmptyLatentHunyuan3Dv2`, `VAEDecodeHunyuan3D`, `VoxelToMesh` surface net, `SaveGLB`). The output GLB is untextured;
colour comes from projecting the views (`tools/voxel_from_mesh.py`). Run them with `tools/img2mesh_hunyuan.py`
(`prep` cuts and centres the figure on white, `run` uploads, queues and copies the GLB).
**Licence: Tencent Hunyuan3D Community License — not valid in the EU, the UK or South Korea.**
Weights are Tencent's official files in `/home/wrysk/ComfyUI-Shared/models/checkpoints/`.

| file | role | model files | defaults |
| --- | --- | --- | --- |
| `hunyuan3d-v21-i2m.json` | single image to mesh | `hunyuan_3d_v2.1.safetensors` (Hunyuan3D 2.1 DiT + VAE + image encoder in one checkpoint) | Image on node 2 (`LoadImage`, centre-cropped by node 13), latent resolution 4096 (node 4), 30 steps, cfg 5, euler/normal, seed node 7, octree 256 (node 8), surface net threshold 0.6 (node 9). RTX 5090: 16–18 s per mesh including queue (four colonists, 2026-10-22). |
| `hunyuan3d-v2mv-i2m.json` | front/left/back/right views to mesh | `hunyuan3d-dit-v2-mv_fp16.safetensors` (Hunyuan3D 2mv) | `LoadImage` nodes 20–23 (front, left, back, right; `img2mesh_hunyuan.py` drops unused views), latent 3072, 20 steps, cfg 7.5, euler/normal, octree 256. RTX 5090: 14–16 s per mesh with three views. |

## TRELLIS.2 image-to-mesh with colour (added 2026-10-22)

Microsoft TRELLIS.2 (4B, **MIT**) through ComfyUI's native nodes (0.42.1; no custom nodes), image encoder DINOv3 ViT-L/16
(**Meta DINOv3 License**, gated; accepted by Wrysk). Graph follows ComfyUI's own template `3d_pixal3d_trellis2_image_to_model`
with the TRELLIS.2 switch on: structure (12 steps, cfg 7.5, shift 5, CFG 1 after 66.7 %, rescale 0.7) → shape 512 (20 steps,
cfg 7.5, CFG 1 after 76.9 %, rescale 0.5) → upsample to 1536 → shape 1536 (12 steps) → texture (12 steps, cfg 1); seeds
56/42/42/43. Then `DecimateMesh` to 700k faces (midpoint) and `PaintMesh` (each vertex takes its nearest texture voxel's base
colour) → `SaveGLB` with per-vertex `COLOR_0` (= sRGB ** 2.2). The template's remesh/UV-unwrap/texture-bake branch is left out.
Run with `tools/img2mesh_trellis2.py` (uploads image + mask, queues, copies the GLB); voxelise with
`tools/voxel_from_mesh.py --colour-from mesh`.

**Known failure (2026-10-22):** flat-colour vector-style inputs (the GPT "large flat areas of solid colour" redraws in
`runs/colonist-voxel-colour-2026-10-22/flat/`) give good geometry but a black texture (vertex colour median 0), for all
four figures, with another seed and with either mask; the shaded concept art colours normally in the same ComfyUI session.
Feed it shaded art. Evidence: `runs/colonist-trellis2-flat-2026-10-22/` (`overview-flat.png`, `diag/`).

| file | role | model files | defaults |
| --- | --- | --- | --- |
| `trellis2-i2m.json` | single image to coloured mesh | `diffusion_models/trellis_2_bf16.safetensors`, `vae/trellis_2_shape_vae_bf16.safetensors`, `vae/trellis_2_texture_vae_bf16.safetensors` (Comfy-Org/TRELLIS.2, Comfy's repackage of microsoft/TRELLIS.2-4B), `clip_vision/dinov3-vitl16-pretrain-lvd1689m.safetensors` (facebook/dinov3-vitl16-pretrain-lvd1689m `model.safetensors`, renamed). All four match the repos' sha256 (checked 2026-10-22). | Image node 5 (`LoadImage`), mask node 6 (`LoadImageMask`, red channel, white = figure, **same size as the image**), crop node 7 (`ImageCropToMask` 1024², pad 1.0, black behind), seeds on KSamplers 13/18/20/23, upsample resolution node 19, face budget node 27. RTX 5090 (2026-10-22, with the decimate node at 700k faces): 55–86 s per mesh warm, queue included; GPU 0 peak 19.4–22.0 GB used for the whole card. Before decimation: 208 s cold, 167 s warm, 25.7–28.8 GB (the 1.2 GB GLB export dominated). Undecimated output is ~25 M vertices / 49 M triangles (1.2 GB GLB), hence node 27. |

## Transparent sprites

Wrap the subject exactly as Wrysk specified:

> This is an RGBA format image with transparency. `<subject>`. The image has an alpha
> channel and a transparent background.

On `qwen21-official-t2i.json` this yields a genuinely transparent RGBA PNG — the S6
glowcap check at seed 101 came back **747 104 / 1 048 576 pixels with alpha < 10** (71.2 %
cut clean around the log).

**The prompt must not also ask for a background.** The same wrapper with the old S6
sentence "isolated and centred on a plain solid black background" returned RGBA with a
fully opaque alpha (0 pixels under 10, min 134) on both this template and the hand-built
graph. Sprite cards keep "isolated and centred, side view" and let the wrapper own the
background.

No LoRA was downloaded for these graphs.
