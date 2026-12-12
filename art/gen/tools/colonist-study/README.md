# Colonist proportion studies

Workshop candidates for the adult colonists. Each silhouette starts from cross sections in fine cells.
The torso, arms, hands, legs and feet blend before the head and hair are added. No pack or garment
controls a body measurement. All three frames share the same 256-cell height with hair.

From the checkout root, run the CPU job

```sh
lab quick --name colonist-form --threads 1 --mem-gb 3 -- sh art/gen/tools/colonist-study/run.sh runs/colonist-form --glb
```

Omit `--glb` for just the grids and previews. See `lineup.png` for the proportion choice and
`three-frames.png` for the turns. The images use orthographic views of the bind grids with soft
lighting. The GLBs use the existing rest and walk clips, which adjust arm position.

The NPZ grids use forward, up, left axes. Within a frame, swap the hair array between builds
and give occupied hair cells bone 4. Hair covers face paint, which covers the base. Zero is empty,
other values are one-based palette indices. Base layers are painted on. The face is a shared
placeholder. The hands have a thumb and grouped fingers.

The check covers connected volumes, mirror symmetry before hair, hair exchange, shoulder contours,
and GLB indices, weights and animation values. Visual checks of animated joints, clothing fit and
in-game appearance are still pending. This study has no installer.
